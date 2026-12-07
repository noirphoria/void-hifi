use crate::audio::spectrum::SpectrumAnalyzer;
#[cfg(test)]
use crate::audio::spectrum::NUM_BANDS;
use crate::models::format_time;
use crate::ui::{BloomCtx, TEXT_DIM, TEXT_SECONDARY};
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Pos2, Rect, Sense, Ui, Vec2,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum VisualizerStyle {
    SolidWave,
    MirroredBars,
    TwinRibbon,
    PulseDots,
}

impl VisualizerStyle {
    pub const ALL: [VisualizerStyle; 4] = [
        VisualizerStyle::SolidWave,
        VisualizerStyle::MirroredBars,
        VisualizerStyle::TwinRibbon,
        VisualizerStyle::PulseDots,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            VisualizerStyle::SolidWave => "Сплошная волна",
            VisualizerStyle::MirroredBars => "Столбики",
            VisualizerStyle::TwinRibbon => "Двойная нить",
            VisualizerStyle::PulseDots => "Точки",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            VisualizerStyle::SolidWave => "Solid Wave",
            VisualizerStyle::MirroredBars => "Bars",
            VisualizerStyle::TwinRibbon => "Dual Ribbon",
            VisualizerStyle::PulseDots => "Pulse Dots",
        }
    }
}

pub struct LiveSeekOutput {
    pub seek_to_secs: Option<f64>,
    pub is_dragging: bool,
    pub drag_preview_secs: Option<f64>,
    pub gpu_slot: Option<crate::gpu::scene::VisualizerGpuSlot>,
}

#[cfg(test)]
#[inline]
fn sample_spectrum_smooth(spectrum: &SpectrumAnalyzer, u: f32, sensitivity: f32) -> f32 {
    let mirrored = (1.0 - (u * 2.0 - 1.0).abs()).clamp(0.0, 1.0);
    let band_pos =
        ((1.0 - mirrored.powf(0.85)) * (NUM_BANDS - 1) as f32).clamp(0.0, (NUM_BANDS - 1) as f32);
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

    let sens = sensitivity.clamp(0.20, 3.0);
    let scaled = ((spec_val - 0.018).max(0.0)) * sens;
    // Soft-knee saturation so cranking sensitivity boosts quiet detail without harsh flat clipping
    (scaled / (1.0 + scaled * 0.32)).clamp(0.0, 1.25)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_live_frequency_seek_bar(
    ui: &mut Ui,
    _spectrum: &SpectrumAnalyzer,
    live_pos_secs: f64,
    duration_secs: f64,
    enabled: bool,
    visualizer_enabled: bool,
    visualizer_style: VisualizerStyle,
    visualizer_height: f32,
    visualizer_sensitivity: f32,
    show_seek_dot: bool,
    bloom: BloomCtx,
    accent: Color32,
    compact: bool,
    _time_now: f64,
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
    let mut gpu_slot = None;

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

        let line_thickness = 1.8 + hover_t * 0.5;
        let unplayed_gray = 96.0 + hover_t * 20.0;
        let style_id = match visualizer_style {
            VisualizerStyle::SolidWave => 0,
            VisualizerStyle::MirroredBars => 1,
            VisualizerStyle::TwinRibbon => 2,
            VisualizerStyle::PulseDots => 3,
        };
        gpu_slot = Some(crate::gpu::scene::VisualizerGpuSlot {
            bar_rect: rect,
            clip_rect: ui.clip_rect().intersect(rect.expand(16.0)),
            style_id,
            visualizer_enabled,
            seek_enabled: enabled,
            height: visualizer_height,
            sensitivity: visualizer_sensitivity,
            progress: vis_progress,
            accent_rgba: [
                accent.r() as f32 / 255.0,
                accent.g() as f32 / 255.0,
                accent.b() as f32 / 255.0,
                accent.a() as f32 / 255.0,
            ],
            unplayed_rgb: [
                unplayed_gray / 255.0,
                unplayed_gray / 255.0,
                (unplayed_gray + 8.0).min(255.0) / 255.0,
            ],
            line_thickness,
            hover_t,
            show_seek_dot,
            compact,
            bloom_strength: if bloom.is_on() { bloom.strength } else { 0.0 },
            is_dragging,
            duration_secs: total_dur,
            drag_preview_secs,
        });

        if enabled && resp.hovered() {
            if let Some(h_frac) = pointer_frac {
                let hover_secs = (h_frac as f64) * total_dur;
                let tip_lo = rect.left() + 22.0;
                let tip_hi = (rect.right() - 22.0).max(tip_lo);
                let tip_x = (rect.left() + h_frac * rect.width()).clamp(tip_lo, tip_hi);
                let pill = Rect::from_center_size(
                    Pos2::new(tip_x, rect.top() - 10.0),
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
        gpu_slot,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_spectrum_sampling_is_bounded() {
        let spec = SpectrumAnalyzer::new(crate::audio::spectrum::SpectrumTap::new());
        let v = sample_spectrum_smooth(&spec, 0.5, 1.5);
        assert!((0.0..=1.25).contains(&v));
    }
}
