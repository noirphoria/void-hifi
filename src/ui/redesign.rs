use crate::audio::engine::UiSoundKind;
use crate::ui::diffuse::CoverPalette;
use crate::ui::{emit_ui_sfx, Spring1D, PEARL_WHITE, PURE_WHITE, TEXT_SECONDARY};
use egui::{
    Align2, Color32, ColorImage, CornerRadius, CursorIcon, Painter, Pos2, Rect, Sense, Stroke, Ui,
    Vec2,
};

#[inline]
fn lerp_u8(a: f32, b: f32, t: f32) -> u8 {
    (a + (b - a) * t.clamp(0.0, 1.0)).clamp(0.0, 255.0).round() as u8
}

#[inline]
pub fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
pub fn palette_hash(p: &CoverPalette) -> u64 {
    let q = |c: [f32; 3]| -> u64 {
        let r = (c[0].clamp(0.0, 1.0) * 255.0).round() as u64;
        let g = (c[1].clamp(0.0, 1.0) * 255.0).round() as u64;
        let b = (c[2].clamp(0.0, 1.0) * 255.0).round() as u64;
        (r << 16) | (g << 8) | b
    };
    (q(p.primary) << 40) ^ (q(p.secondary) << 20) ^ q(p.tertiary) ^ (q(p.deep) << 7)
}

/// Generates a subtle top ambient glow (`64x36`) for the Library stage fading into `#07070d`.
#[allow(dead_code)]
pub fn build_library_ambient_glow(p: &CoverPalette) -> ColorImage {
    let w = 64usize;
    let h = 36usize;
    let spread = |c: [f32; 3]| -> f32 { c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]) };
    let max_chroma = spread(p.primary).max(spread(p.secondary)).max(spread(p.tertiary));

    let (left_glow, right_glow) = if max_chroma < 0.08 {
        ([0.30, 0.16, 0.72], [0.10, 0.28, 0.76])
    } else {
        (
            [
                (p.primary[0] * 0.85).clamp(0.10, 0.60),
                (p.primary[1] * 0.72).clamp(0.06, 0.44),
                (p.primary[2] * 0.95).clamp(0.18, 0.72),
            ],
            [
                (p.secondary[0] * 0.70).clamp(0.06, 0.48),
                (p.secondary[1] * 0.80).clamp(0.08, 0.50),
                (p.secondary[2] * 0.98).clamp(0.20, 0.74),
            ],
        )
    };
    let bg_base = [7.0 / 255.0, 7.0 / 255.0, 13.0 / 255.0];

    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let v = y as f32 / ((h - 1) as f32);
        let fade_y = (1.0 - v).powf(1.55);
        for x in 0..w {
            let u = x as f32 / ((w - 1) as f32);
            let d_l = (u - 0.18).powi(2) * 1.4 + (v + 0.05).powi(2) * 2.2;
            let d_r = (u - 0.82).powi(2) * 1.4 + (v + 0.05).powi(2) * 2.4;
            let wl = (-d_l * 2.4).exp();
            let wr = (-d_r * 2.6).exp();
            let mix_col = [
                left_glow[0] * wl + right_glow[0] * wr,
                left_glow[1] * wl + right_glow[1] * wr,
                left_glow[2] * wl + right_glow[2] * wr,
            ];
            let strength = (fade_y * 0.54).clamp(0.0, 0.54);
            let rgb = [
                (bg_base[0] + mix_col[0] * strength).clamp(0.0, 1.0),
                (bg_base[1] + mix_col[1] * strength).clamp(0.0, 1.0),
                (bg_base[2] + mix_col[2] * strength).clamp(0.0, 1.0),
            ];
            pixels.push(Color32::from_rgb(
                (rgb[0] * 255.0).round() as u8,
                (rgb[1] * 255.0).round() as u8,
                (rgb[2] * 255.0).round() as u8,
            ));
        }
    }
    ColorImage {
        size: [w, h],
        pixels,
    }
}

/// Generates a smooth diagonal 3-stop mesh gradient for the Library Hero banner.
/// Falls back to a rich cosmic indigo-violet-blue wash when the cover palette is monochrome/dark.
pub fn build_hero_gradient_image(p: &CoverPalette) -> ColorImage {
    let w = 48usize;
    let h = 20usize;

    let spread = |c: [f32; 3]| -> f32 {
        c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
    };
    let max_chroma = spread(p.primary).max(spread(p.secondary)).max(spread(p.tertiary));

    let (c0, c1, c2) = if max_chroma < 0.08 {
        (
            [0.36, 0.22, 0.88],
            [0.74, 0.14, 0.72],
            [0.06, 0.24, 0.72],
        )
    } else {
        let boost = |c: [f32; 3], gain: f32| -> [f32; 3] {
            let scaled = [
                (c[0] * gain).clamp(0.05, 0.92),
                (c[1] * gain).clamp(0.04, 0.86),
                (c[2] * gain).clamp(0.08, 0.95),
            ];
            let luma = 0.2126 * scaled[0] + 0.7152 * scaled[1] + 0.0722 * scaled[2];
            // Clamp bright/white covers so white text and glass badges on Hero stay sharp and readable.
            let sat = [
                (luma + (scaled[0] - luma) * 1.25).clamp(0.04, 0.92),
                (luma + (scaled[1] - luma) * 1.25).clamp(0.03, 0.86),
                (luma + (scaled[2] - luma) * 1.25).clamp(0.06, 0.95),
            ];
            let post_luma = 0.2126 * sat[0] + 0.7152 * sat[1] + 0.0722 * sat[2];
            if post_luma > 0.36 {
                let k = 0.36 / post_luma;
                [sat[0] * k, sat[1] * k, sat[2] * k]
            } else {
                sat
            }
        };
        (
            boost(p.primary, 1.24),
            boost(p.tertiary, 1.28),
            boost(p.secondary, 1.12),
        )
    };
    let c_deep = [
        (p.deep[0] * 0.85 + 0.03).clamp(0.03, 0.12),
        (p.deep[1] * 0.85 + 0.04).clamp(0.04, 0.14),
        (p.deep[2] * 0.95 + 0.10).clamp(0.08, 0.28),
    ];

    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let v = y as f32 / ((h - 1) as f32);
        for x in 0..w {
            let u = x as f32 / ((w - 1) as f32);
            let diag = (u * 0.78 + v * 0.22).clamp(0.0, 1.0);
            let base = if diag < 0.45 {
                lerp_rgb(c0, c1, diag / 0.45)
            } else {
                lerp_rgb(c1, c2, (diag - 0.45) / 0.55)
            };
            let right_shade = ((u - 0.52).max(0.0) / 0.48).powf(1.4) * 0.46 + v * 0.16;
            let rgb = lerp_rgb(base, c_deep, right_shade.clamp(0.0, 0.64));
            pixels.push(Color32::from_rgb(
                (rgb[0] * 255.0).round() as u8,
                (rgb[1] * 255.0).round() as u8,
                (rgb[2] * 255.0).round() as u8,
            ));
        }
    }
    ColorImage {
        size: [w, h],
        pixels,
    }
}

pub fn paint_floating_shadow_alpha(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    opacity_scale: f32,
) {
    let s = opacity_scale.clamp(0.0, 1.0);
    let ease = s * s;
    if ease < 0.005 {
        return;
    }
    // 5-layer progressive feathered ambient shadow (very low alpha per pass so no hard dark edge peeks out)
    const LAYERS: [(f32, f32, u8, f32); 5] = [
        (14.0, 11.0, 11, 4.0),
        (10.0, 8.0, 8, 7.0),
        (6.5, 5.5, 5, 10.0),
        (3.5, 3.5, 3, 13.0),
        (1.0, 1.5, 1, 15.0),
    ];
    for &(expand_px, dy_px, r_add, base_a) in &LAYERS {
        let a = (base_a * ease).round().clamp(0.0, 255.0) as u8;
        if a > 0 {
            painter.rect_filled(
                rect.expand(expand_px).translate(Vec2::new(0.0, dy_px)),
                CornerRadius::same(radius.saturating_add(r_add)),
                Color32::from_rgba_unmultiplied(0, 0, 0, a),
            );
        }
    }
}

pub fn paint_floating_shadow(painter: &Painter, rect: Rect, radius: u8) {
    paint_floating_shadow_alpha(painter, rect, radius, 1.0);
}

pub fn paint_glass_card(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    fill_alpha: u8,
    border_alpha: u8,
) {
    let op = crate::ui::current_panel_opacity(painter.ctx());
    let base_a = crate::ui::panel_surface_alpha(op) as f32;
    let eff_fill = ((fill_alpha as f32 / 220.0).clamp(0.25, 1.0) * base_a)
        .round()
        .clamp(0.0, 236.0) as u8;
    if eff_fill > 0 {
        painter.rect_filled(
            rect,
            CornerRadius::same(radius),
            Color32::from_rgba_unmultiplied(15, 16, 22, eff_fill),
        );
    }
    if border_alpha > 0 {
        let base_brd = crate::ui::panel_border_alpha(op, 0.0) as f32;
        let scale = (border_alpha as f32 / 24.0).clamp(0.45, 2.2);
        let eff_brd = (base_brd * scale).round().clamp(8.0, 180.0) as u8;
        painter.rect_stroke(
            rect,
            CornerRadius::same(radius),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, eff_brd)),
            egui::StrokeKind::Inside,
        );
    }
}

pub fn paint_bento_spectrum(painter: &Painter, rect: Rect, bands: &[f32], accent: Color32) {
    if bands.is_empty() || rect.width() < 24.0 || rect.height() < 12.0 {
        return;
    }
    let count = bands.len().min(32);
    let gap = 3.0_f32;
    let bar_w = ((rect.width() - gap * (count.saturating_sub(1) as f32)) / (count as f32)).max(2.0);
    let max_h = rect.height();
    for (i, &val) in bands.iter().take(count).enumerate() {
        let v = val.clamp(0.06, 1.0);
        let bh = (max_h * v).max(4.0);
        let x = rect.left() + (i as f32) * (bar_w + gap);
        let r = Rect::from_min_max(
            Pos2::new(x, rect.bottom() - bh),
            Pos2::new((x + bar_w).min(rect.right()), rect.bottom()),
        );
        let alpha = (155.0 + v * 95.0).min(250.0) as u8;
        let col = Color32::from_rgba_unmultiplied(
            lerp_u8(215.0, accent.r() as f32, 0.25),
            lerp_u8(218.0, accent.g() as f32, 0.25),
            lerp_u8(226.0, accent.b() as f32, 0.25),
            alpha,
        );
        painter.rect_filled(r, CornerRadius::same((bar_w * 0.48).clamp(1.0, 4.0) as u8), col);
    }
}

/// Animated 3-bar live equalizer indicator for active track rows / floating pill.
#[allow(dead_code)]
pub fn paint_live_eq_bars(
    painter: &Painter,
    rect: Rect,
    time: f64,
    is_playing: bool,
    color: Color32,
) {
    let bw = (rect.width() * 0.20).clamp(1.8, 3.0);
    let gap = bw * 0.95;
    let total_w = bw * 3.0 + gap * 2.0;
    let x0 = rect.center().x - total_w * 0.5;
    for i in 0..3 {
        let h_frac = if is_playing {
            let phase = time * (5.2 + i as f64 * 1.35) + (i as f64) * 1.4;
            0.35 + 0.62 * (phase.sin() * 0.5 + 0.5) as f32
        } else {
            match i {
                0 => 0.36,
                1 => 0.58,
                _ => 0.42,
            }
        };
        let bh = (rect.height() * h_frac).max(3.0);
        let bx = x0 + (i as f32) * (bw + gap);
        let br = Rect::from_min_size(
            Pos2::new(bx, rect.bottom() - bh),
            Vec2::new(bw, bh),
        );
        painter.rect_filled(br, CornerRadius::same(1), color);
    }
}

/// Smooth spring-animated segmented pill bar (`Lyrics | Up next | Details` or `Albums | Artists | Songs`).
pub fn paint_segmented_capsule(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash + Copy,
    labels: &[&str],
    active_idx: usize,
    spring: &mut Spring1D,
    glass_active_pill: bool,
    capsule_h: f32,
) -> Option<usize> {
    if labels.is_empty() {
        return None;
    }
    let font = crate::ui::ui_semibold_font(12.2);
    let mut widths = Vec::with_capacity(labels.len());
    for &lbl in labels {
        let g = ui.painter().layout_no_wrap(lbl.to_string(), font.clone(), PURE_WHITE);
        widths.push((g.size().x + 22.0).max(52.0));
    }
    let pad = 3.0_f32;
    let gap = 2.0_f32;
    let total_w: f32 = widths.iter().sum::<f32>() + gap * ((widths.len() - 1) as f32) + pad * 2.0;
    let (cap_rect, _) = ui.allocate_exact_size(Vec2::new(total_w, capsule_h), Sense::hover());

    let cr = (capsule_h * 0.48) as u8;
    let op = crate::ui::current_panel_opacity(ui.ctx());
    let cap_a = ((crate::ui::panel_surface_alpha(op) as f32) * 0.72)
        .round()
        .clamp(0.0, 200.0) as u8;
    if cap_a > 1 {
        ui.painter().rect_filled(
            cap_rect,
            CornerRadius::same(cr),
            Color32::from_rgba_unmultiplied(10, 10, 20, cap_a),
        );
    }
    ui.painter().rect_stroke(
        cap_rect,
        CornerRadius::same(cr),
        Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(255, 255, 255, crate::ui::panel_border_alpha(op, 0.0)),
        ),
        egui::StrokeKind::Inside,
    );

    let mut xs = Vec::with_capacity(labels.len());
    let mut cur_x = cap_rect.left() + pad;
    for &w in &widths {
        xs.push((cur_x, w));
        cur_x += w + gap;
    }

    let target_idx = active_idx.min(labels.len() - 1);
    spring.target = target_idx as f32;
    let pos_f = spring.pos.clamp(0.0, (labels.len() - 1) as f32);
    let lo = (pos_f.floor() as usize).min(labels.len() - 1);
    let hi = (lo + 1).min(labels.len() - 1);
    let frac = pos_f - (lo as f32);
    let pill_x = xs[lo].0 + (xs[hi].0 - xs[lo].0) * frac;
    let pill_w = xs[lo].1 + (xs[hi].1 - xs[lo].1) * frac;

    let pill_rect = Rect::from_min_size(
        Pos2::new(pill_x, cap_rect.top() + 3.0),
        Vec2::new(pill_w, capsule_h - 6.0),
    );
    let pill_cr = ((capsule_h - 6.0) * 0.48) as u8;
    let pill_fill = if glass_active_pill {
        Color32::from_rgba_unmultiplied(255, 255, 255, 22)
    } else {
        PURE_WHITE
    };
    ui.painter().rect_filled(pill_rect, CornerRadius::same(pill_cr), pill_fill);

    let mut clicked = None;
    for (i, &lbl) in labels.iter().enumerate() {
        let seg_r = Rect::from_min_size(
            Pos2::new(xs[i].0, cap_rect.top()),
            Vec2::new(xs[i].1, capsule_h),
        );
        let resp = ui
            .interact(seg_r, ui.id().with((id_salt, i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        if resp.clicked() {
            clicked = Some(i);
            emit_ui_sfx(ui.ctx(), UiSoundKind::TabSwitch);
        }

        let dist = (pos_f - (i as f32)).abs().clamp(0.0, 1.0);
        let active_t = 1.0 - dist;
        let col = if glass_active_pill {
            let base = if resp.hovered() { PEARL_WHITE } else { TEXT_SECONDARY };
            Color32::from_rgb(
                lerp_u8(base.r() as f32, 255.0, active_t),
                lerp_u8(base.g() as f32, 255.0, active_t),
                lerp_u8(base.b() as f32, 255.0, active_t),
            )
        } else {
            let off_a = if resp.hovered() { 235.0 } else { 175.0 };
            Color32::from_rgba_unmultiplied(
                lerp_u8(255.0, 10.0, active_t),
                lerp_u8(255.0, 10.0, active_t),
                lerp_u8(255.0, 14.0, active_t),
                lerp_u8(off_a, 255.0, active_t),
            )
        };

        ui.painter()
            .text(seg_r.center(), Align2::CENTER_CENTER, lbl, font.clone(), col);
    }

    clicked
}
