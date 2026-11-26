use crate::audio::spectrum::{SpectrumAnalyzer, NUM_BANDS};
use crate::models::format_time;
use crate::ui::diffuse::paint_gaussian_bloom;
use crate::ui::{BloomCtx, TEXT_DIM, TEXT_SECONDARY};
use egui::{Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

pub struct LiveSeekOutput {
    pub seek_to_secs: Option<f64>,
    pub is_dragging: bool,
    pub drag_preview_secs: Option<f64>,
}

#[allow(clippy::too_many_arguments)]
pub fn draw_live_frequency_seek_bar(
    ui: &mut Ui,
    spectrum: &SpectrumAnalyzer,
    live_pos_secs: f64,
    duration_secs: f64,
    enabled: bool,
    visualizer_enabled: bool,
    visualizer_height: f32,
    bloom: BloomCtx,
    accent: Color32,
    compact: bool,
    time_now: f64,
    current_drag_secs: Option<f64>,
) -> LiveSeekOutput {
    let total_dur = if duration_secs > 0.05 {
        duration_secs
    } else {
        live_pos_secs.max(1.0)
    };
    let effective_secs = current_drag_secs.unwrap_or(live_pos_secs).clamp(0.0, total_dur);
    let progress = (effective_secs / total_dur).clamp(0.0, 1.0) as f32;

    let mut seek_to_secs = None;
    let mut is_dragging = false;
    let mut drag_preview_secs = current_drag_secs;

    let bar_h = if compact { 24.0 } else { 30.0 };
    let time_w = if compact { 38.0 } else { 46.0 };

    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(time_w, bar_h),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(format_time(effective_secs))
                        .font(FontId::monospace(if compact { 9.5 } else { 11.0 }))
                        .color(accent),
                );
            },
        );

        let bar_w = (ui.available_width() - time_w - 6.0).max(70.0);
        let sense = if enabled {
            Sense::click_and_drag()
        } else {
            Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bar_w, bar_h), sense);
        let resp = if enabled {
            resp.on_hover_cursor(CursorIcon::PointingHand)
        } else {
            resp
        };

        let hover_t = ui.ctx().animate_bool_with_time_and_easing(
            ui.make_persistent_id("live_wave_seek_hover"),
            resp.hovered() || resp.dragged(),
            0.18,
            egui::emath::easing::cubic_out,
        );

        let pointer_frac = resp
            .interact_pointer_pos()
            .or_else(|| resp.hover_pos())
            .map(|p| ((p.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0));

        if enabled {
            if resp.dragged() {
                if let Some(f) = pointer_frac {
                    is_dragging = true;
                    drag_preview_secs = Some((f as f64) * total_dur);
                }
            } else if resp.drag_stopped() {
                if let Some(preview) =
                    current_drag_secs.or_else(|| pointer_frac.map(|f| (f as f64) * total_dur))
                {
                    seek_to_secs = Some(preview.clamp(0.0, total_dur));
                    drag_preview_secs = None;
                }
            } else if resp.clicked() {
                if let Some(f) = pointer_frac {
                    seek_to_secs = Some((f as f64) * total_dur);
                    drag_preview_secs = None;
                }
            }
        }

        let vis_progress = drag_preview_secs
            .map(|s| (s / total_dur).clamp(0.0, 1.0) as f32)
            .unwrap_or(progress);

        let painter = ui.painter_at(rect.expand(16.0));
        let center_y = rect.center().y;
        let playhead_x = rect.left() + rect.width() * vis_progress;

        let line_thickness = 1.8 + hover_t * 0.5;

        if visualizer_enabled && visualizer_height > 0.02 {
            // SOLID OPAQUE WAVEFORM MODE:
            // NO semi-transparent inner line! One single solid opaque wave whose silent frequencies
            // naturally rest at a minimal thin line (`min_hh`) of the exact same solid color!
            let max_energy = spectrum.bands.iter().copied().fold(0.0_f32, f32::max);
            let n_pts = (rect.width() / 2.4).round().clamp(88.0, 320.0) as usize;
            let min_hh = line_thickness * 0.5;
            let max_extra_h = (bar_h * 0.44 * visualizer_height.clamp(0.05, 1.4) - min_hh).max(0.0);
            let phase_t = time_now as f32;

            let mut smooth_h = vec![min_hh; n_pts + 1];

            if max_energy > 0.003 && max_extra_h > 0.2 {
                let mut raw_extra = vec![0.0_f32; n_pts + 1];
                for (i, slot) in raw_extra.iter_mut().enumerate() {
                    let u = (i as f32) / (n_pts as f32);
                    let mirrored = (1.0 - (u * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
                    let band_pos = ((1.0 - mirrored.powf(0.85)) * (NUM_BANDS - 1) as f32)
                        .clamp(0.0, (NUM_BANDS - 1) as f32);
                    let b1 = band_pos.floor() as isize;
                    let bf = band_pos - b1 as f32;
                    let sb = |idx: isize| -> f32 {
                        spectrum.bands[idx.clamp(0, (NUM_BANDS - 1) as isize) as usize]
                    };
                    let (p0, p1, p2, p3) = (sb(b1 - 1), sb(b1), sb(b1 + 1), sb(b1 + 2));
                    let bf2 = bf * bf;
                    let bf3 = bf2 * bf;
                    let spec_val = 0.5
                        * ((2.0 * p1)
                            + (-p0 + p2) * bf
                            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * bf2
                            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * bf3)
                            .max(0.0);

                    // Quiet bands stay cleanly at 0 extra height (= minimal baseline line!)
                    let gated = ((spec_val - 0.025) / 0.975).max(0.0);
                    let edge_taper = (std::f32::consts::PI * u).sin().powf(0.65);
                    let wave_travel = 0.78
                        + 0.14 * (u * 15.0 - phase_t * 4.1).sin()
                        + 0.08 * (u * 27.0 + phase_t * 2.9).cos();
                    *slot = gated * edge_taper * wave_travel * max_extra_h;
                }

                for i in 0..=n_pts {
                    let g = |off: isize| -> f32 {
                        raw_extra[(i as isize + off).clamp(0, n_pts as isize) as usize]
                    };
                    let blurred =
                        g(-2) * 0.09 + g(-1) * 0.24 + g(0) * 0.34 + g(1) * 0.24 + g(2) * 0.09;
                    smooth_h[i] = min_hh + blurred;
                }
            }

            if bloom.is_on() && vis_progress > 0.005 {
                let played_idx = ((vis_progress * n_pts as f32) as usize).clamp(1, n_pts);
                let peak_played = smooth_h[..=played_idx]
                    .iter()
                    .copied()
                    .fold(min_hh, f32::max);
                let glow_rect = Rect::from_min_max(
                    Pos2::new(rect.left(), center_y - peak_played.max(2.0)),
                    Pos2::new(playhead_x, center_y + peak_played.max(2.0)),
                );
                paint_gaussian_bloom(
                    &painter,
                    bloom.tex,
                    glow_rect,
                    accent,
                    bloom.strength * (0.28 + hover_t * 0.15),
                );
            }

            // Build ONE solid opaque wave mesh (4 vertical vertices per column: AA-top, solid-top, solid-bot, AA-bot)
            let mut mesh = egui::Mesh::default();
            mesh.vertices.reserve((n_pts + 1) * 4);
            mesh.indices.reserve(n_pts * 3 * 6);

            let unplayed_gray = 96.0 + hover_t * 20.0;
            let unplayed_rgb = [unplayed_gray, unplayed_gray, unplayed_gray + 8.0];
            let played_rgb = [accent.r() as f32, accent.g() as f32, accent.b() as f32];
            let step_u = 1.0 / (n_pts as f32);
            let aa = 0.85_f32;

            for (i, &hh) in smooth_h.iter().enumerate() {
                let u = (i as f32) * step_u;
                let x = rect.left() + u * rect.width();

                let cov = ((vis_progress - u) / (step_u * 1.4).max(1e-4) + 0.5).clamp(0.0, 1.0);
                let cr = (unplayed_rgb[0] + (played_rgb[0] - unplayed_rgb[0]) * cov) as u8;
                let cg = (unplayed_rgb[1] + (played_rgb[1] - unplayed_rgb[1]) * cov) as u8;
                let cb = (unplayed_rgb[2] + (played_rgb[2] - unplayed_rgb[2]) * cov) as u8;

                let c_solid = Color32::from_rgb(cr, cg, cb);
                let c_aa = Color32::TRANSPARENT;

                for &(yv, col) in &[
                    (center_y - hh - aa, c_aa),
                    (center_y - hh, c_solid),
                    (center_y + hh, c_solid),
                    (center_y + hh + aa, c_aa),
                ] {
                    mesh.vertices.push(egui::epaint::Vertex {
                        pos: Pos2::new(x, yv),
                        uv: egui::epaint::WHITE_UV,
                        color: col,
                    });
                }

                if i > 0 {
                    let prev_b = ((i - 1) * 4) as u32;
                    let cur_b = (i * 4) as u32;
                    for band in 0..3_u32 {
                        let a0 = prev_b + band;
                        let a1 = prev_b + band + 1;
                        let b0 = cur_b + band;
                        let b1 = cur_b + band + 1;
                        mesh.indices.extend_from_slice(&[a0, b0, a1, a1, b0, b1]);
                    }
                }
            }

            painter.add(egui::Shape::mesh(mesh));
        } else {
            // Classic flat timeline when waveform mode is disabled
            let unplayed_g = (96.0 + hover_t * 20.0) as u8;
            painter.line_segment(
                [Pos2::new(playhead_x, center_y), Pos2::new(rect.right(), center_y)],
                Stroke::new(
                    line_thickness,
                    Color32::from_rgb(unplayed_g, unplayed_g, unplayed_g.saturating_add(8)),
                ),
            );
            if vis_progress > 0.001 {
                if bloom.is_on() {
                    let played_rect = Rect::from_min_max(
                        Pos2::new(rect.left(), center_y - 2.0),
                        Pos2::new(playhead_x, center_y + 2.0),
                    );
                    paint_gaussian_bloom(
                        &painter,
                        bloom.tex,
                        played_rect,
                        accent,
                        bloom.strength * (0.28 + hover_t * 0.15),
                    );
                }
                painter.line_segment(
                    [Pos2::new(rect.left(), center_y), Pos2::new(playhead_x, center_y)],
                    Stroke::new(line_thickness, accent),
                );
            }
        }

        // Delicate Micro-Dot Playhead (`2.0px` radius at rest) with pixel-free Gaussian Bloom!
        if enabled {
            let dot_r = 2.0 + hover_t * 1.15;
            if bloom.is_on() {
                paint_gaussian_bloom(
                    &painter,
                    bloom.tex,
                    Rect::from_center_size(Pos2::new(playhead_x, center_y), Vec2::splat(dot_r * 3.0)),
                    accent,
                    bloom.strength * (0.45 + hover_t * 0.35),
                );
            }
            painter.circle_filled(Pos2::new(playhead_x, center_y), dot_r, Color32::WHITE);
        }

        if enabled && resp.hovered() {
            if let Some(h_frac) = pointer_frac {
                let hover_secs = (h_frac as f64) * total_dur;
                let tip_x = (rect.left() + h_frac * rect.width())
                    .clamp(rect.left() + 22.0, rect.right() - 22.0);
                let pill = Rect::from_center_size(
                    Pos2::new(tip_x, rect.top() - 6.0),
                    Vec2::new(42.0, 15.0),
                );
                ui.painter()
                    .rect_filled(pill, CornerRadius::same(6), Color32::from_rgb(20, 20, 24));
                ui.painter().text(
                    pill.center(),
                    Align2::CENTER_CENTER,
                    format_time(hover_secs),
                    FontId::monospace(9.0),
                    accent,
                );
            }
        }

        ui.allocate_ui_with_layout(
            Vec2::new(time_w, bar_h),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(format_time(duration_secs))
                        .font(FontId::monospace(if compact { 9.5 } else { 11.0 }))
                        .color(if duration_secs > 0.0 {
                            TEXT_SECONDARY
                        } else {
                            TEXT_DIM
                        }),
                );
            },
        );
    });

    LiveSeekOutput {
        seek_to_secs,
        is_dragging,
        drag_preview_secs,
    }
}
