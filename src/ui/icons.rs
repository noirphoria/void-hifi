use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Shape, Stroke, Vec2};

#[allow(dead_code)]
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
    ExpandWindow,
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
    Karaoke,
    SwapSides,
    Headphones,
    Speakers,
    SortAsc,
    SortDesc,
    Trash,
    Edit,
    Stats,
    Streaming,
    YouTubeMusic,
    Spotify,
    YandexMusic,
    Tidal,
    Qobuz,
    Discord,
    NavBack,
    NavForward,
    Sparkle,
    Check,
    DragGrip,
    SignalPath,
    Keyboard,
    Command,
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
            draw_mini_player_icon(painter, center, size, color);
        }
        Icon::ExpandWindow => {
            draw_expand_window_icon(painter, center, size, color);
        }
        Icon::Fullscreen => {
            let d = r * 0.72;
            let arm = r * 0.38;
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + Vec2::new(sx * d, sy * d);
                painter.add(Shape::line(
                    vec![
                        corner + Vec2::new(-sx * arm, 0.0),
                        corner,
                        corner + Vec2::new(0.0, -sy * arm),
                    ],
                    stroke,
                ));
            }
        }
        Icon::FullscreenExit => {
            let d = r * 0.30;
            let arm = r * 0.42;
            for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let corner = center + Vec2::new(sx * d, sy * d);
                painter.add(Shape::line(
                    vec![
                        corner + Vec2::new(sx * arm, 0.0),
                        corner,
                        corner + Vec2::new(0.0, sy * arm),
                    ],
                    stroke,
                ));
            }
        }
        Icon::Play => {
            let offset_x = r * 0.10;
            let pts = vec![
                Pos2::new(center.x - r * 0.44 + offset_x, center.y - r * 0.64),
                Pos2::new(center.x - r * 0.44 + offset_x, center.y + r * 0.64),
                Pos2::new(center.x + r * 0.58 + offset_x, center.y),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Pause => {
            let bw = (r * 0.36).clamp(2.4, 5.0);
            let bh = r * 1.18;
            let gap = r * 0.34;
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(center.x - gap, center.y), Vec2::new(bw, bh)),
                CornerRadius::same(2),
                color,
            );
            painter.rect_filled(
                Rect::from_center_size(Pos2::new(center.x + gap, center.y), Vec2::new(bw, bh)),
                CornerRadius::same(2),
                color,
            );
        }
        Icon::Prev => {
            let h = r * 0.48;
            let p_left = vec![
                Pos2::new(center.x - r * 0.64, center.y),
                Pos2::new(center.x, center.y - h),
                Pos2::new(center.x, center.y + h),
            ];
            let p_right = vec![
                Pos2::new(center.x, center.y),
                Pos2::new(center.x + r * 0.64, center.y - h),
                Pos2::new(center.x + r * 0.64, center.y + h),
            ];
            painter.add(Shape::convex_polygon(p_left, color, Stroke::NONE));
            painter.add(Shape::convex_polygon(p_right, color, Stroke::NONE));
        }
        Icon::Next => {
            let h = r * 0.48;
            let p_left = vec![
                Pos2::new(center.x - r * 0.64, center.y - h),
                Pos2::new(center.x, center.y),
                Pos2::new(center.x - r * 0.64, center.y + h),
            ];
            let p_right = vec![
                Pos2::new(center.x, center.y - h),
                Pos2::new(center.x + r * 0.64, center.y),
                Pos2::new(center.x, center.y + h),
            ];
            painter.add(Shape::convex_polygon(p_left, color, Stroke::NONE));
            painter.add(Shape::convex_polygon(p_right, color, Stroke::NONE));
        }
        Icon::Shuffle => {
            let x0 = center.x - r * 0.66;
            let x1 = center.x + r * 0.64;
            let y_top = center.y - r * 0.40;
            let y_bot = center.y + r * 0.40;
            painter.add(Shape::line(
                vec![
                    Pos2::new(x0, y_top),
                    Pos2::new(center.x - r * 0.22, y_top),
                    Pos2::new(center.x - r * 0.06, y_top + r * 0.14),
                    Pos2::new(center.x + r * 0.08, y_bot - r * 0.14),
                    Pos2::new(center.x + r * 0.24, y_bot),
                    Pos2::new(x1, y_bot),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    Pos2::new(x0, y_bot),
                    Pos2::new(center.x - r * 0.22, y_bot),
                    Pos2::new(center.x - r * 0.06, y_bot - r * 0.14),
                    Pos2::new(center.x + r * 0.08, y_top + r * 0.14),
                    Pos2::new(center.x + r * 0.24, y_top),
                    Pos2::new(x1, y_top),
                ],
                stroke,
            ));
            for ay in [y_top, y_bot] {
                painter.line_segment([Pos2::new(x1 - r * 0.22, ay - r * 0.18), Pos2::new(x1, ay)], stroke);
                painter.line_segment([Pos2::new(x1 - r * 0.22, ay + r * 0.18), Pos2::new(x1, ay)], stroke);
            }
        }
        Icon::Repeat | Icon::RepeatOne => {
            let rect = Rect::from_center_size(center, Vec2::new(size * 0.82, size * 0.56));
            painter.rect_stroke(rect, CornerRadius::same(4), stroke, egui::StrokeKind::Inside);
            let tip = Pos2::new(rect.right() - r * 0.14, rect.top());
            painter.line_segment([tip + Vec2::new(-r * 0.20, -r * 0.18), tip], stroke);
            painter.line_segment([tip + Vec2::new(-r * 0.20, r * 0.18), tip], stroke);
            if icon == Icon::RepeatOne {
                let s1 = Stroke::new(sw * 1.10, color);
                painter.line_segment(
                    [Pos2::new(center.x + r * 0.02, center.y - r * 0.20), Pos2::new(center.x + r * 0.02, center.y + r * 0.20)],
                    s1,
                );
                painter.line_segment(
                    [Pos2::new(center.x - r * 0.10, center.y - r * 0.10), Pos2::new(center.x + r * 0.02, center.y - r * 0.20)],
                    s1,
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
            // Crisp Apple-style symmetric heart (mirrored right half -> exact geometric symmetry, no cusp artifacts).
            let lobe_r = r * 0.36;
            let lobe_dx = r * 0.32;
            let lobe_y = center.y - r * 0.18;
            let cleft_y = lobe_y - lobe_r * 0.46;
            let tip_y = center.y + r * 0.62;
            if icon == Icon::HeartFilled {
                let left_c = Pos2::new(center.x - lobe_dx, lobe_y);
                let right_c = Pos2::new(center.x + lobe_dx, lobe_y);
                painter.circle_filled(left_c, lobe_r, color);
                painter.circle_filled(right_c, lobe_r, color);
                let body = vec![
                    Pos2::new(center.x, cleft_y),
                    Pos2::new(center.x + lobe_dx + lobe_r * 0.86, lobe_y + lobe_r * 0.50),
                    Pos2::new(center.x + r * 0.42, center.y + r * 0.24),
                    Pos2::new(center.x, tip_y),
                    Pos2::new(center.x - r * 0.42, center.y + r * 0.24),
                    Pos2::new(center.x - lobe_dx - lobe_r * 0.86, lobe_y + lobe_r * 0.50),
                ];
                painter.add(Shape::convex_polygon(body, color, Stroke::NONE));
            } else {
                let mut half = Vec::with_capacity(11);
                half.push(Pos2::new(center.x, cleft_y));
                let a0 = -2.66_f32;
                let a1 = 0.52_f32;
                for step in 1..=8 {
                    let a = a0 + (step as f32 / 8.0) * (a1 - a0);
                    half.push(Pos2::new(
                        center.x + lobe_dx + a.cos() * lobe_r,
                        lobe_y + a.sin() * lobe_r,
                    ));
                }
                half.push(Pos2::new(center.x + r * 0.42, center.y + r * 0.24));
                let mut pts = Vec::with_capacity(half.len() * 2 + 1);
                pts.extend_from_slice(&half);
                pts.push(Pos2::new(center.x, tip_y));
                for p in half.iter().rev() {
                    pts.push(Pos2::new(2.0 * center.x - p.x, p.y));
                }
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
            // Crisp continuous folder silhouette (connected tab + body, never a floating dash!)
            let w = r * 1.62;
            let h = r * 1.24;
            let left = center.x - w * 0.5;
            let right = center.x + w * 0.5;
            let top_tab = center.y - h * 0.52;
            let top_body = center.y - h * 0.24;
            let bot = center.y + h * 0.52;
            let tab_r = left + w * 0.40;
            let tab_slope = left + w * 0.52;

            let outline = vec![
                Pos2::new(left, top_tab + 1.5),
                Pos2::new(left + 1.5, top_tab),
                Pos2::new(tab_r, top_tab),
                Pos2::new(tab_slope, top_body),
                Pos2::new(right - 1.5, top_body),
                Pos2::new(right, top_body + 1.5),
                Pos2::new(right, bot - 1.5),
                Pos2::new(right - 1.5, bot),
                Pos2::new(left + 1.5, bot),
                Pos2::new(left, bot - 1.5),
                Pos2::new(left, top_tab + 1.5),
            ];
            painter.add(Shape::line(outline, stroke));

            if icon == Icon::FolderPlus {
                let pc = Pos2::new(center.x, (top_body + bot) * 0.5);
                let arm = r * 0.28;
                painter.line_segment([Pos2::new(pc.x - arm, pc.y), Pos2::new(pc.x + arm, pc.y)], stroke);
                painter.line_segment([Pos2::new(pc.x, pc.y - arm), Pos2::new(pc.x, pc.y + arm)], stroke);
            }
        }
        Icon::FileAudio => {
            // Crisp document page with folded top-right ear + eighth-note inside
            let w = r * 1.32;
            let h = r * 1.64;
            let l = center.x - w * 0.5;
            let rt = center.x + w * 0.5;
            let t = center.y - h * 0.5;
            let b = center.y + h * 0.5;
            let fold = w * 0.34;

            painter.add(Shape::line(
                vec![
                    Pos2::new(l, t),
                    Pos2::new(rt - fold, t),
                    Pos2::new(rt, t + fold),
                    Pos2::new(rt, b),
                    Pos2::new(l, b),
                    Pos2::new(l, t),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    Pos2::new(rt - fold, t),
                    Pos2::new(rt - fold, t + fold),
                    Pos2::new(rt, t + fold),
                ],
                Stroke::new(sw * 0.85, color),
            ));
            let head = Pos2::new(center.x - r * 0.12, center.y + r * 0.28);
            painter.circle_filled(head, r * 0.19, color);
            let stem_top = Pos2::new(head.x + r * 0.15, center.y - r * 0.26);
            painter.line_segment(
                [Pos2::new(head.x + r * 0.15, head.y), stem_top],
                Stroke::new(sw * 0.95, color),
            );
            painter.line_segment(
                [stem_top, stem_top + Vec2::new(r * 0.26, r * 0.14)],
                Stroke::new(sw * 0.95, color),
            );
        }
        Icon::Refresh => {
            let rad = r * 0.72;
            let mut arc_pts = Vec::with_capacity(20);
            for i in 0..19 {
                let ang = -0.85 + (i as f32 / 18.0) * 4.95;
                arc_pts.push(center + Vec2::new(ang.cos(), ang.sin()) * rad);
            }
            painter.add(Shape::line(arc_pts, stroke));
            let tip_ang = -0.85_f32;
            let tip = center + Vec2::new(tip_ang.cos(), tip_ang.sin()) * rad;
            painter.line_segment([tip, tip + Vec2::new(-r * 0.34, -r * 0.04)], stroke);
            painter.line_segment([tip, tip + Vec2::new(-r * 0.02, r * 0.34)], stroke);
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
        Icon::Karaoke => {
            // Studio vocal microphone capsule + stand arc
            let cap = Rect::from_center_size(
                Pos2::new(center.x, center.y - r * 0.24),
                Vec2::new(r * 0.62, r * 0.92),
            );
            painter.rect_stroke(cap, CornerRadius::same(4), stroke, egui::StrokeKind::Inside);
            let mut arc_pts = Vec::with_capacity(11);
            for i in 0..=10 {
                let ang = std::f32::consts::PI * (i as f32 / 10.0);
                arc_pts.push(Pos2::new(
                    center.x - ang.cos() * r * 0.62,
                    center.y - r * 0.14 + ang.sin() * r * 0.62,
                ));
            }
            painter.add(Shape::line(arc_pts, stroke));
            painter.line_segment(
                [Pos2::new(center.x, center.y + r * 0.48), Pos2::new(center.x, center.y + r * 0.80)],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.34, center.y + r * 0.80),
                    Pos2::new(center.x + r * 0.34, center.y + r * 0.80),
                ],
                stroke,
            );
        }
        Icon::SwapSides => {
            // Crisp bidirectional horizontal swap arrows (⇄)
            let y1 = center.y - r * 0.32;
            let y2 = center.y + r * 0.32;
            painter.line_segment([Pos2::new(center.x - r * 0.68, y1), Pos2::new(center.x + r * 0.68, y1)], stroke);
            painter.line_segment([Pos2::new(center.x + r * 0.68, y1), Pos2::new(center.x + r * 0.34, y1 - r * 0.28)], stroke);
            painter.line_segment([Pos2::new(center.x + r * 0.68, y1), Pos2::new(center.x + r * 0.34, y1 + r * 0.28)], stroke);

            painter.line_segment([Pos2::new(center.x + r * 0.68, y2), Pos2::new(center.x - r * 0.68, y2)], stroke);
            painter.line_segment([Pos2::new(center.x - r * 0.68, y2), Pos2::new(center.x - r * 0.34, y2 - r * 0.28)], stroke);
            painter.line_segment([Pos2::new(center.x - r * 0.68, y2), Pos2::new(center.x - r * 0.34, y2 + r * 0.28)], stroke);
        }
        Icon::Headphones => {
            draw_headphones_icon(painter, center, size, color);
        }
        Icon::Speakers => {
            let cab = Rect::from_center_size(center, Vec2::new(r * 1.18, r * 1.58));
            painter.rect_stroke(cab, CornerRadius::same(3), stroke, egui::StrokeKind::Inside);
            painter.circle_filled(Pos2::new(center.x, center.y - r * 0.40), r * 0.13, color);
            painter.circle_stroke(Pos2::new(center.x, center.y + r * 0.24), r * 0.32, stroke);
        }
        Icon::SortAsc => {
            painter.line_segment([Pos2::new(center.x, center.y + r * 0.62), Pos2::new(center.x, center.y - r * 0.60)], stroke);
            painter.line_segment([Pos2::new(center.x, center.y - r * 0.60), Pos2::new(center.x - r * 0.42, center.y - r * 0.16)], stroke);
            painter.line_segment([Pos2::new(center.x, center.y - r * 0.60), Pos2::new(center.x + r * 0.42, center.y - r * 0.16)], stroke);
        }
        Icon::SortDesc => {
            painter.line_segment([Pos2::new(center.x, center.y - r * 0.62), Pos2::new(center.x, center.y + r * 0.60)], stroke);
            painter.line_segment([Pos2::new(center.x, center.y + r * 0.60), Pos2::new(center.x - r * 0.42, center.y + r * 0.16)], stroke);
            painter.line_segment([Pos2::new(center.x, center.y + r * 0.60), Pos2::new(center.x + r * 0.42, center.y + r * 0.16)], stroke);
        }
        Icon::Trash => {
            let top_y = center.y - r * 0.50;
            let bot_y = center.y + r * 0.72;
            let hw_top = r * 0.54;
            let hw_bot = r * 0.44;
            painter.line_segment(
                [Pos2::new(center.x - r * 0.68, top_y), Pos2::new(center.x + r * 0.68, top_y)],
                stroke,
            );
            painter.line_segment(
                [
                    Pos2::new(center.x - r * 0.24, top_y - r * 0.22),
                    Pos2::new(center.x + r * 0.24, top_y - r * 0.22),
                ],
                stroke,
            );
            painter.add(Shape::line(
                vec![
                    Pos2::new(center.x - hw_top, top_y + 0.5),
                    Pos2::new(center.x - hw_bot, bot_y),
                    Pos2::new(center.x + hw_bot, bot_y),
                    Pos2::new(center.x + hw_top, top_y + 0.5),
                ],
                stroke,
            ));
            for sx in [-0.16_f32, 0.16] {
                painter.line_segment(
                    [
                        Pos2::new(center.x + r * sx, top_y + r * 0.26),
                        Pos2::new(center.x + r * sx, bot_y - r * 0.22),
                    ],
                    Stroke::new(sw * 0.85, color),
                );
            }
        }
        Icon::Edit => {
            let p_tip = center + Vec2::new(-r * 0.66, r * 0.66);
            let p_base = center + Vec2::new(r * 0.52, -r * 0.52);
            let ortho = Vec2::new(0.707, 0.707) * (r * 0.22);
            let a1 = p_tip + Vec2::new(r * 0.28, -r * 0.06);
            let a2 = p_tip + Vec2::new(r * 0.06, -r * 0.28);
            painter.add(Shape::line(
                vec![p_tip, a2, p_base - ortho, p_base + ortho, a1, p_tip],
                stroke,
            ));
        }
        Icon::Stats => {
            let bot = center.y + r * 0.62;
            let w = (r * 0.30).max(2.0);
            let bars = [(-0.48_f32, 0.68_f32), (0.0, 1.24_f32), (0.48, 0.96_f32)];
            for (ox, h_mul) in bars {
                let h = r * h_mul;
                let rect = Rect::from_min_max(
                    Pos2::new(center.x + r * ox - w * 0.5, bot - h),
                    Pos2::new(center.x + r * ox + w * 0.5, bot),
                );
                painter.rect_filled(rect, CornerRadius::same(2), color);
            }
        }
        Icon::Streaming => {
            painter.circle_filled(center, (r * 0.19).max(1.8), color);
            for (rad_m, ang_span) in [(0.48_f32, 0.72_f32), (0.78_f32, 0.62_f32)] {
                let rad = r * rad_m;
                for side in [-1.0_f32, 1.0_f32] {
                    let base_ang = if side < 0.0 { std::f32::consts::PI } else { 0.0 };
                    let pts: Vec<Pos2> = (0..=8)
                        .map(|k| {
                            let t = (k as f32 / 8.0) * 2.0 - 1.0;
                            let a = base_ang + t * ang_span;
                            Pos2::new(center.x + rad * a.cos(), center.y + rad * a.sin())
                        })
                        .collect();
                    painter.add(Shape::line(pts, stroke));
                }
            }
        }
        Icon::YouTubeMusic => {
            painter.circle_stroke(center, r * 0.80, stroke);
            let tri = vec![
                Pos2::new(center.x - r * 0.24, center.y - r * 0.34),
                Pos2::new(center.x + r * 0.38, center.y),
                Pos2::new(center.x - r * 0.24, center.y + r * 0.34),
            ];
            painter.add(Shape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::Spotify => {
            painter.circle_stroke(center, r * 0.80, stroke);
            for (y_off, half_w, curve) in [
                (-0.24_f32, 0.44_f32, 0.08_f32),
                (0.02_f32, 0.36_f32, 0.07_f32),
                (0.26_f32, 0.28_f32, 0.05_f32),
            ] {
                let pts: Vec<Pos2> = (0..=8)
                    .map(|k| {
                        let t = (k as f32 / 8.0) * 2.0 - 1.0;
                        let x = center.x + t * r * half_w;
                        let y = center.y + r * y_off - (1.0 - t * t) * r * curve;
                        Pos2::new(x, y)
                    })
                    .collect();
                painter.add(Shape::line(pts, stroke));
            }
        }
        Icon::YandexMusic => {
            painter.circle_stroke(center, r * 0.80, stroke);
            let stem_x = center.x + r * 0.14;
            painter.line_segment(
                [
                    Pos2::new(stem_x, center.y - r * 0.36),
                    Pos2::new(stem_x, center.y + r * 0.28),
                ],
                stroke,
            );
            painter.circle_filled(
                Pos2::new(stem_x - r * 0.22, center.y + r * 0.28),
                (r * 0.18).max(1.8),
                color,
            );
            painter.line_segment(
                [
                    Pos2::new(stem_x, center.y - r * 0.36),
                    Pos2::new(stem_x + r * 0.24, center.y - r * 0.16),
                ],
                stroke,
            );
        }
        Icon::Tidal => {
            let d = r * 0.23;
            for (ox, oy) in [(-0.46_f32, -0.18_f32), (0.0, -0.18), (0.46, -0.18), (0.0, 0.28)] {
                let c = Pos2::new(center.x + r * ox, center.y + r * oy);
                let diamond = vec![
                    Pos2::new(c.x, c.y - d),
                    Pos2::new(c.x + d, c.y),
                    Pos2::new(c.x, c.y + d),
                    Pos2::new(c.x - d, c.y),
                ];
                painter.add(Shape::convex_polygon(diamond, color, Stroke::NONE));
            }
        }
        Icon::Qobuz => {
            painter.circle_stroke(center, r * 0.66, stroke);
            painter.circle_filled(center, (r * 0.17).max(1.6), color);
            painter.line_segment(
                [
                    Pos2::new(center.x + r * 0.22, center.y + r * 0.22),
                    Pos2::new(center.x + r * 0.72, center.y + r * 0.72),
                ],
                stroke,
            );
        }
        Icon::Discord => {
            let body = Rect::from_center_size(center, Vec2::new(size * 0.84, size * 0.62));
            painter.rect_stroke(body, CornerRadius::same(4), stroke, egui::StrokeKind::Inside);
            painter.circle_filled(
                Pos2::new(center.x - r * 0.24, center.y),
                (r * 0.13).max(1.5),
                color,
            );
            painter.circle_filled(
                Pos2::new(center.x + r * 0.24, center.y),
                (r * 0.13).max(1.5),
                color,
            );
        }
        Icon::NavBack => {
            let tip = Pos2::new(center.x - r * 0.26, center.y);
            painter.line_segment(
                [Pos2::new(center.x + r * 0.22, center.y - r * 0.44), tip],
                stroke,
            );
            painter.line_segment(
                [tip, Pos2::new(center.x + r * 0.22, center.y + r * 0.44)],
                stroke,
            );
        }
        Icon::NavForward => {
            let tip = Pos2::new(center.x + r * 0.26, center.y);
            painter.line_segment(
                [Pos2::new(center.x - r * 0.22, center.y - r * 0.44), tip],
                stroke,
            );
            painter.line_segment(
                [tip, Pos2::new(center.x - r * 0.22, center.y + r * 0.44)],
                stroke,
            );
        }
        Icon::Sparkle => {
            let outer = r * 0.92;
            let diag = r * 0.28;
            let pts = vec![
                Pos2::new(center.x, center.y - outer),
                Pos2::new(center.x + diag, center.y - diag),
                Pos2::new(center.x + outer, center.y),
                Pos2::new(center.x + diag, center.y + diag),
                Pos2::new(center.x, center.y + outer),
                Pos2::new(center.x - diag, center.y + diag),
                Pos2::new(center.x - outer, center.y),
                Pos2::new(center.x - diag, center.y - diag),
            ];
            painter.add(Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Check => {
            let w = (size * 0.14).clamp(1.6, 2.6);
            let a = Pos2::new(center.x - r * 0.55, center.y + r * 0.05);
            let b = Pos2::new(center.x - r * 0.12, center.y + r * 0.48);
            let c = Pos2::new(center.x + r * 0.62, center.y - r * 0.44);
            painter.line_segment([a, b], Stroke::new(w, color));
            painter.line_segment([b, c], Stroke::new(w, color));
            painter.circle_filled(a, w * 0.45, color);
            painter.circle_filled(b, w * 0.45, color);
            painter.circle_filled(c, w * 0.45, color);
        }
        Icon::DragGrip => {
            let rad = (size * 0.105).clamp(1.1, 1.7);
            let dx = r * 0.26;
            for dy in [-r * 0.46, 0.0, r * 0.46] {
                painter.circle_filled(Pos2::new(center.x - dx, center.y + dy), rad, color);
                painter.circle_filled(Pos2::new(center.x + dx, center.y + dy), rad, color);
            }
        }
        Icon::SignalPath => {
            draw_signal_path_icon(painter, center, size, color);
        }
        Icon::Keyboard => {
            draw_keyboard_icon(painter, center, size, color);
        }
        Icon::Command => {
            draw_command_icon(painter, center, size, color);
        }
    }
}

/// Crisp Picture-in-Picture / compact mini-window icon (outer rounded frame + bottom-right mini card).
#[allow(dead_code)]
pub fn draw_mini_player_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);

    let outer = Rect::from_center_size(center, Vec2::new(size * 0.88, size * 0.74));
    let outer_cr = CornerRadius::same((size * 0.16).round().clamp(2.0, 4.0) as u8);
    painter.rect_stroke(outer, outer_cr, stroke, egui::StrokeKind::Inside);

    let inset = sw + (size * 0.075).clamp(1.0, 2.0);
    let pip_w = size * 0.34;
    let pip_h = size * 0.26;
    let pip_max = Pos2::new(outer.right() - inset, outer.bottom() - inset);
    let pip_min = Pos2::new(pip_max.x - pip_w, pip_max.y - pip_h);
    let pip_cr = CornerRadius::same((size * 0.09).round().clamp(1.0, 2.0) as u8);
    painter.rect_filled(Rect::from_min_max(pip_min, pip_max), pip_cr, color);
}

/// Crisp diagonal outward arrows ("Expand / Return to Full Window" for Mini DAP toggle).
#[allow(dead_code)]
pub fn draw_expand_window_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);
    let inner = r * 0.16;
    let outer = r * 0.74;
    let head = r * 0.44;

    let tr_start = Pos2::new(center.x + inner, center.y - inner);
    let tr_tip = Pos2::new(center.x + outer, center.y - outer);
    painter.line_segment([tr_start, tr_tip], stroke);
    painter.add(Shape::line(
        vec![
            Pos2::new(tr_tip.x - head, tr_tip.y),
            tr_tip,
            Pos2::new(tr_tip.x, tr_tip.y + head),
        ],
        stroke,
    ));

    let bl_start = Pos2::new(center.x - inner, center.y + inner);
    let bl_tip = Pos2::new(center.x - outer, center.y + outer);
    painter.line_segment([bl_start, bl_tip], stroke);
    painter.add(Shape::line(
        vec![
            Pos2::new(bl_tip.x + head, bl_tip.y),
            bl_tip,
            Pos2::new(bl_tip.x, bl_tip.y - head),
        ],
        stroke,
    ));
}

/// Crisp minimalist over-ear headphones vector icon (Headphones / AutoEQ).
#[allow(dead_code)]
pub fn draw_headphones_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);

    let mut headband = Vec::with_capacity(15);
    for i in 0..=14 {
        let ang = std::f32::consts::PI + std::f32::consts::PI * (i as f32 / 14.0);
        headband.push(Pos2::new(
            center.x + ang.cos() * r * 0.72,
            center.y + r * 0.12 + ang.sin() * r * 0.76,
        ));
    }
    painter.add(Shape::line(headband, stroke));
    for sgn in [-1.0_f32, 1.0] {
        let cup = Rect::from_center_size(
            Pos2::new(center.x + sgn * r * 0.66, center.y + r * 0.30),
            Vec2::new(r * 0.34, r * 0.64),
        );
        painter.rect_filled(cup, CornerRadius::same(3), color);
    }
}

/// Minimalist audio signal path / DSP chain icon (endpoint terminals + live acoustic trace).
#[allow(dead_code)]
pub fn draw_signal_path_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);
    let dot_r = (r * 0.18).clamp(1.4, 2.4);

    let left_pt = Pos2::new(center.x - r * 0.74, center.y);
    let right_pt = Pos2::new(center.x + r * 0.74, center.y);
    painter.circle_filled(left_pt, dot_r, color);
    painter.circle_filled(right_pt, dot_r, color);

    let trace = vec![
        left_pt,
        Pos2::new(center.x - r * 0.42, center.y),
        Pos2::new(center.x - r * 0.22, center.y - r * 0.58),
        Pos2::new(center.x + r * 0.02, center.y + r * 0.58),
        Pos2::new(center.x + r * 0.24, center.y - r * 0.32),
        Pos2::new(center.x + r * 0.40, center.y),
        right_pt,
    ];
    painter.add(Shape::line(trace, stroke));
}

/// Crisp minimalist keyboard chassis with keycap pips and spacebar (Keyboard Shortcuts).
#[allow(dead_code)]
pub fn draw_keyboard_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);

    let body = Rect::from_center_size(center, Vec2::new(size * 0.90, size * 0.62));
    painter.rect_stroke(body, CornerRadius::same(3), stroke, egui::StrokeKind::Inside);

    let key_stroke = Stroke::new((sw * 0.95).clamp(1.1, 1.8), color);
    let top_y = center.y - r * 0.16;
    let key_hw = r * 0.11;
    for ox in [-0.46_f32, 0.0, 0.46] {
        let kx = center.x + r * ox;
        painter.line_segment(
            [Pos2::new(kx - key_hw, top_y), Pos2::new(kx + key_hw, top_y)],
            key_stroke,
        );
    }

    let bot_y = center.y + r * 0.20;
    painter.line_segment(
        [
            Pos2::new(center.x - r * 0.42, bot_y),
            Pos2::new(center.x + r * 0.42, bot_y),
        ],
        key_stroke,
    );
}

/// Classic symmetric looped-square command key symbol (Command Search / Palette).
#[allow(dead_code)]
pub fn draw_command_icon(painter: &Painter, center: Pos2, size: f32, color: Color32) {
    let r = size * 0.5;
    let sw = (size * 0.105).clamp(1.2, 2.0);
    let stroke = Stroke::new(sw, color);

    let d = r * 0.26;
    let lr = r * 0.25;
    let span = d + lr;

    // Central horizontal & vertical connecting rails
    painter.line_segment(
        [Pos2::new(center.x - d, center.y - span), Pos2::new(center.x - d, center.y + span)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x + d, center.y - span), Pos2::new(center.x + d, center.y + span)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x - span, center.y - d), Pos2::new(center.x + span, center.y - d)],
        stroke,
    );
    painter.line_segment(
        [Pos2::new(center.x - span, center.y + d), Pos2::new(center.x + span, center.y + d)],
        stroke,
    );

    // 4 tangent 270-degree corner loops
    let pi = std::f32::consts::PI;
    let half_pi = std::f32::consts::FRAC_PI_2;
    let loops = [
        (Pos2::new(center.x + span, center.y - span), pi, 2.5 * pi),
        (Pos2::new(center.x + span, center.y + span), -half_pi, pi),
        (Pos2::new(center.x - span, center.y + span), 0.0, 1.5 * pi),
        (Pos2::new(center.x - span, center.y - span), half_pi, 2.0 * pi),
    ];
    for (lc, a0, a1) in loops {
        let mut pts = Vec::with_capacity(11);
        for step in 0..=10 {
            let a = a0 + (a1 - a0) * (step as f32 / 10.0);
            pts.push(Pos2::new(lc.x + a.cos() * lr, lc.y + a.sin() * lr));
        }
        painter.add(Shape::line(pts, stroke));
    }
}

/// Generates anti-aliased RGBA pixels for the VOID "V" application icon (used by eframe & Win32 taskbar).
pub fn generate_void_v_icon_rgba(sz: u32) -> Vec<u8> {
    let mut out = vec![0u8; (sz * sz * 4) as usize];
    let inv = 1.0 / (sz.max(1) as f32);
    let aa = (2.2 / sz.max(1) as f32).max(0.006);

    let dist_seg = |px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32| -> f32 {
        let (vx, vy) = (bx - ax, by - ay);
        let len2 = vx * vx + vy * vy;
        let t = if len2 > 1e-6 {
            (((px - ax) * vx + (py - ay) * vy) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        ((px - (ax + t * vx)).powi(2) + (py - (ay + t * vy)).powi(2)).sqrt()
    };

    for y in 0..sz {
        for x in 0..sz {
            let nx = ((x as f32 + 0.5) * inv) * 2.0 - 1.0;
            let ny = ((y as f32 + 0.5) * inv) * 2.0 - 1.0;

            let qx = nx.abs() - 0.90 + 0.40;
            let qy = ny.abs() - 0.90 + 0.40;
            let d_box = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - 0.40;
            let box_cov = ((aa - d_box) / (2.0 * aa)).clamp(0.0, 1.0);
            if box_cov <= 0.001 {
                continue;
            }

            let rad = (nx * nx + (ny + 0.12) * (ny + 0.12)).sqrt();
            let glow = (1.0 - (rad / 1.05).clamp(0.0, 1.0)).powi(2);
            let mut r = 9.0 + glow * 26.0;
            let mut g = 9.0 + glow * 26.0;
            let mut b = 12.0 + glow * 32.0;

            let border = (1.0 - ((d_box + 0.045).abs() / (aa * 1.45)).clamp(0.0, 1.0)) * 0.24;
            r += border * 220.0;
            g += border * 220.0;
            b += border * 235.0;

            let d_v = dist_seg(nx, ny, -0.44, -0.42, 0.0, 0.46)
                .min(dist_seg(nx, ny, 0.44, -0.42, 0.0, 0.46));
            let half_thick = 0.125;
            let v_cov = ((half_thick + aa - d_v) / (2.0 * aa)).clamp(0.0, 1.0);
            let v_halo = (-((d_v - half_thick).max(0.0) * 5.2).powi(2)).exp() * 0.22;
            r += v_halo * 210.0;
            g += v_halo * 210.0;
            b += v_halo * 230.0;

            let groove = ((0.022 + aa * 0.7
                - dist_seg(nx, ny, -0.44, -0.42, -0.13, 0.20)
                    .min(dist_seg(nx, ny, 0.44, -0.42, 0.13, 0.20)))
                / (aa * 1.4))
                .clamp(0.0, 1.0)
                * 0.38;
            let v_lum = 248.0 * (1.0 - groove);

            r = r * (1.0 - v_cov) + v_lum * v_cov;
            g = g * (1.0 - v_cov) + v_lum * v_cov;
            b = b * (1.0 - v_cov) + (v_lum + 4.0).min(255.0) * v_cov;

            let idx = ((y * sz + x) * 4) as usize;
            out[idx] = r.clamp(0.0, 255.0).round() as u8;
            out[idx + 1] = g.clamp(0.0, 255.0).round() as u8;
            out[idx + 2] = b.clamp(0.0, 255.0).round() as u8;
            out[idx + 3] = (box_cov * 255.0).round() as u8;
        }
    }
    out
}
