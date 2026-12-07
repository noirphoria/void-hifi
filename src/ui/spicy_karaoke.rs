use crate::lyrics::{LyricLine, LyricWordSpan, LyricsDocument};
use crate::ui::spicy_bold_font;
use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Galley, Painter, Pos2, Rect,
    RichText, Sense, Stroke, Ui, Vec2,
};
use std::sync::Arc;

/// Marker emitted inside egui paint stream so the wgpu compositor can bracket
/// depth-of-field / additive-glow lyric buckets and apply a half-res WGSL Gaussian blur.
#[derive(Clone, Debug)]
pub enum KaraokeBlurMarker {
    Begin,
    End {
        viewport_rect: Rect,
        blur_radius_px: f32,
        intensity: f32,
        additive_glow: bool,
    },
}

fn emit_begin_offscreen_layer(painter: &Painter, viewport_rect: Rect) {
    painter.add(egui::PaintCallback {
        rect: viewport_rect,
        callback: Arc::new(KaraokeBlurMarker::Begin),
    });
}

fn emit_composite_blurred_layer(
    painter: &Painter,
    viewport_rect: Rect,
    blur_radius_px: f32,
    intensity: f32,
    additive_glow: bool,
) {
    painter.add(egui::PaintCallback {
        rect: viewport_rect,
        callback: Arc::new(KaraokeBlurMarker::End {
            viewport_rect,
            blur_radius_px,
            intensity,
            additive_glow,
        }),
    });
}

#[derive(Clone, Debug, Default)]
struct SpicyLineMotion {
    y_pos: f32,
    y_vel: f32,
    stagger_delay: f32,
    focus: f32,
    focus_vel: f32,
    hover_t: f32,
}

#[derive(Clone)]
struct VisualSpanRow {
    indices: Vec<usize>,
    galleys: Vec<Arc<Galley>>,
    xs: Vec<f32>,
    ws: Vec<f32>,
    row_w: f32,
}

struct MeasuredLine {
    spans: Vec<LyricWordSpan>,
    lead_rows: Vec<VisualSpanRow>,
    bg_spans: Vec<LyricWordSpan>,
    bg_rows: Vec<VisualSpanRow>,
    lead_h: f32,
    block_h: f32,
    base_y: f32,
    is_pure_dots: bool,
}

pub struct SpicyKaraokeOutput {
    pub clicked_seek_secs: Option<f64>,
    pub animating: bool,
    pub camera_vel: f32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct LayoutCacheKey {
    lyrics_fingerprint: u64,
    wrap_w_x10: i32,
    base_sz_x10: i32,
    bg_sz_x10: i32,
    line_gap_x10: i32,
    is_synced: bool,
    font_sig: u64,
}

fn lyrics_fingerprint(docs: &LyricsDocument) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (docs.lines.len() as u64);
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            h ^= b as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h ^= 0xff;
    };
    mix(&[u8::from(docs.is_synced)]);
    for l in &docs.lines {
        mix(&l.time_secs.to_bits().to_le_bytes());
        mix(&l.end_secs.to_bits().to_le_bytes());
        mix(l.text.as_bytes());
        mix(l.bg_text.as_bytes());
        mix(&l.word_spans.len().to_le_bytes());
        mix(&l.bg_spans.len().to_le_bytes());
    }
    h
}

fn font_metrics_signature(ctx: &Context, font_id: &FontId) -> u64 {
    ctx.fonts(|f| {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for bits in [
            f.glyph_width(font_id, 'W').to_bits(),
            f.glyph_width(font_id, 'g').to_bits(),
            f.glyph_width(font_id, 'i').to_bits(),
            f.glyph_width(font_id, 'Я').to_bits(),
            f.row_height(font_id).to_bits(),
        ] {
            h ^= bits as u64;
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        h
    })
}

pub struct SpicyKaraokeState {
    track_ticket: u64,
    line_count: usize,
    camera_y: f32,
    camera_vel: f32,
    manual_target_y: f32,
    manual_cooldown: f32,
    last_active_idx: Option<usize>,
    transition_elapsed: f32,
    positions_initialized: bool,
    motions: Vec<SpicyLineMotion>,
    interlude_slot_idx: Option<usize>,
    interlude_expand: f32,
    interlude_expand_vel: f32,
    last_interlude_timing: Option<(f64, f64)>,
    layout_cache_key: Option<LayoutCacheKey>,
    cached_lines: Vec<MeasuredLine>,
    #[cfg(test)]
    pub layout_cache_rebuilds: u64,
}

impl Default for SpicyKaraokeState {
    fn default() -> Self {
        Self::new()
    }
}

impl SpicyKaraokeState {
    pub fn new() -> Self {
        Self {
            track_ticket: 0,
            line_count: 0,
            camera_y: 0.0,
            camera_vel: 0.0,
            manual_target_y: 0.0,
            manual_cooldown: 0.0,
            last_active_idx: None,
            transition_elapsed: 0.0,
            positions_initialized: false,
            motions: Vec::new(),
            interlude_slot_idx: None,
            interlude_expand: 0.0,
            interlude_expand_vel: 0.0,
            last_interlude_timing: None,
            layout_cache_key: None,
            cached_lines: Vec::new(),
            #[cfg(test)]
            layout_cache_rebuilds: 0,
        }
    }

    pub fn reset_for_track(&mut self, ticket: u64, line_count: usize) {
        self.track_ticket = ticket;
        self.line_count = line_count;
        self.camera_y = 0.0;
        self.camera_vel = 0.0;
        self.manual_target_y = 0.0;
        self.manual_cooldown = 0.0;
        self.last_active_idx = None;
        self.transition_elapsed = 0.0;
        self.positions_initialized = false;
        self.motions = vec![SpicyLineMotion::default(); line_count];
        self.interlude_slot_idx = None;
        self.interlude_expand = 0.0;
        self.interlude_expand_vel = 0.0;
        self.last_interlude_timing = None;
        self.layout_cache_key = None;
        self.cached_lines.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        ctx: &Context,
        docs: &LyricsDocument,
        track_ticket: u64,
        pos_secs: f64,
        dt: f32,
        compact: bool,
        font_mul: f32,
        perf_mode: bool,
        accent: Color32,
        ink_rgb: [u8; 3],
        back_to_current_label: &str,
    ) -> SpicyKaraokeOutput {
        let line_count = docs.lines.len();
        if self.track_ticket != track_ticket || self.motions.len() != line_count {
            self.reset_for_track(track_ticket, line_count);
        }

        let viewport_rect = ui.available_rect_before_wrap();
        let viewport_h = viewport_rect.height().max(160.0);
        let avail_w = viewport_rect.width().max(180.0);

        let max_col_w = (avail_w - if compact { 20.0 } else { 44.0 }).clamp(120.0, 860.0);
        let h_inset = if compact { 8.0_f32 } else { 14.0_f32 };
        let wrap_w = (max_col_w - h_inset * 2.0 - 10.0).max(80.0);
        // Reserve ~6% horizontal headroom so scaling active line up by 1.045x never wraps or clips
        let wrap_w_safe = (wrap_w * 0.94).max(76.0);
        let col_left = viewport_rect.left() + ((avail_w - max_col_w) * 0.5).max(0.0);

        let is_synced = docs.is_synced;
        let base_sz = (wrap_w * 0.078).clamp(
            if compact { 22.0 } else { 28.0 },
            if compact { 32.0 } else { 44.0 },
        ) * font_mul
            * if is_synced { 1.0 } else { 0.80 };
        let font_id = spicy_bold_font(base_sz);
        let line_step_h = (base_sz * 1.18).max(22.0);
        let bg_sz = (base_sz * 0.72).clamp(13.0, 29.0);
        let bg_font_id = spicy_bold_font(bg_sz);
        let bg_step_h = (bg_sz * 1.18).max(16.0);
        let line_gap = if compact { 18.0_f32 } else { 26.0_f32 };

        let adj_time = docs.adjusted_time(pos_secs);
        let active_idx = docs.active_index_at(pos_secs);
        let interlude_now = docs.active_interlude_at(pos_secs).filter(|(idx, _, _)| {
            !docs
                .lines
                .get(*idx)
                .is_some_and(|l| l.text.trim() == "• • •")
                && !(*idx > 0
                    && docs
                        .lines
                        .get(*idx - 1)
                        .is_some_and(|l| l.text.trim() == "• • •"))
        });
        let focus_idx = docs.center_focus_index(pos_secs).min(line_count.saturating_sub(1));

        let mut interlude_anim = false;
        if let Some((idx, gs, ge)) = interlude_now {
            if self.interlude_slot_idx != Some(idx) {
                self.interlude_slot_idx = Some(idx);
                self.interlude_expand = 0.0;
                self.interlude_expand_vel = 0.0;
            }
            self.last_interlude_timing = Some((gs, ge));
        }
        let inter_target = if interlude_now.is_some() { 1.0_f32 } else { 0.0_f32 };
        if (self.interlude_expand - inter_target).abs() > 0.004
            || self.interlude_expand_vel.abs() > 0.01
        {
            let omega = 7.5_f32;
            let diff = inter_target - self.interlude_expand;
            let acc = omega * omega * diff - 2.0 * omega * self.interlude_expand_vel;
            self.interlude_expand_vel += acc * dt;
            self.interlude_expand =
                (self.interlude_expand + self.interlude_expand_vel * dt).clamp(0.0, 1.0);
            interlude_anim = true;
        } else {
            self.interlude_expand = inter_target;
            self.interlude_expand_vel = 0.0;
            if interlude_now.is_none() {
                self.interlude_slot_idx = None;
                self.last_interlude_timing = None;
            }
        }
        let interlude_row_h = (base_sz * 1.35).clamp(32.0, 54.0);
        let interlude_slot_total_h = (interlude_row_h + line_gap) * self.interlude_expand;

        // Cached layout: only re-run ab_glyph text shaping when lyrics, width, font, or size actually change!
        let anchor_offset = viewport_h * 0.50;
        let cache_key = LayoutCacheKey {
            lyrics_fingerprint: lyrics_fingerprint(docs),
            wrap_w_x10: (wrap_w_safe * 10.0).round() as i32,
            base_sz_x10: (base_sz * 10.0).round() as i32,
            bg_sz_x10: (bg_sz * 10.0).round() as i32,
            line_gap_x10: (line_gap * 10.0).round() as i32,
            is_synced,
            font_sig: font_metrics_signature(ctx, &font_id),
        };

        if self.layout_cache_key != Some(cache_key) || self.cached_lines.len() != line_count {
            let base_painter = ui.painter_at(viewport_rect);
            self.cached_lines.clear();
            self.cached_lines.reserve(line_count);
            for (i, line) in docs.lines.iter().enumerate() {
                let next_ts = docs
                    .lines
                    .get(i + 1)
                    .map(|nl| nl.time_secs)
                    .unwrap_or(line.time_secs + 3.2);
                let raw_spans = effective_line_spans(line, next_ts, is_synced);
                let is_pure_dots = line.text.trim() == "• • •";

                let (spans, lead_rows, lead_h) = if is_pure_dots {
                    (Vec::new(), Vec::new(), (base_sz * 1.45).clamp(32.0, 56.0))
                } else {
                    let norm_spans =
                        split_overlong_spans(&base_painter, &raw_spans, &font_id, wrap_w_safe);
                    let rows = layout_span_rows(&base_painter, &norm_spans, &font_id, wrap_w_safe);
                    let h = (rows.len().max(1) as f32) * line_step_h;
                    (norm_spans, rows, h)
                };

                let raw_bg_spans = if !line.bg_spans.is_empty() {
                    line.bg_spans.clone()
                } else if !line.bg_text.is_empty() {
                    crate::lyrics::synthesize_proportional_word_spans(
                        &line.bg_text,
                        line.time_secs,
                        line.end_secs.max(next_ts),
                    )
                } else {
                    Vec::new()
                };
                let (bg_spans, bg_rows, bg_h) = if !raw_bg_spans.is_empty() {
                    let norm_bg = split_overlong_spans(
                        &base_painter,
                        &raw_bg_spans,
                        &bg_font_id,
                        wrap_w_safe,
                    );
                    let rows = layout_span_rows(&base_painter, &norm_bg, &bg_font_id, wrap_w_safe);
                    let h = 5.0 + (rows.len() as f32) * bg_step_h;
                    (norm_bg, rows, h)
                } else {
                    (Vec::new(), Vec::new(), 0.0)
                };

                let block_h = lead_h + bg_h;
                self.cached_lines.push(MeasuredLine {
                    spans,
                    lead_rows,
                    bg_spans,
                    bg_rows,
                    lead_h,
                    block_h,
                    base_y: 0.0,
                    is_pure_dots,
                });
            }
            self.layout_cache_key = Some(cache_key);
            #[cfg(test)]
            {
                self.layout_cache_rebuilds += 1;
            }
        }

        let mut cursor_y = if is_synced { anchor_offset } else { 28.0_f32 };
        let mut interlude_base_y: Option<f32> = None;
        for (i, ml) in self.cached_lines.iter_mut().enumerate() {
            if self.interlude_slot_idx == Some(i) && interlude_slot_total_h > 0.5 {
                interlude_base_y = Some(cursor_y);
                cursor_y += interlude_slot_total_h;
            }
            ml.base_y = cursor_y;
            cursor_y += ml.block_h + line_gap;
        }
        let measured = &self.cached_lines;
        let total_content_h =
            cursor_y + if is_synced { anchor_offset } else { viewport_h * 0.35 };

        // Detect active-line transitions to trigger SpicyLyrics staggered cascade wave
        if is_synced && self.last_active_idx != active_idx {
            self.last_active_idx = active_idx;
            self.transition_elapsed = 0.0;
            if let Some(a) = active_idx {
                for (i, m) in self.motions.iter_mut().enumerate() {
                    let delta = (i as isize - a as isize).clamp(0, 8) as f32;
                    m.stagger_delay = if self.manual_cooldown <= 0.0 {
                        delta * 0.036
                    } else {
                        0.0
                    };
                }
            }
        } else {
            self.transition_elapsed += dt;
        }

        let max_cam = (total_content_h - viewport_h).max(0.0);
        // Mouse wheel + anchored middle-button drag manual scroll (continues outside pane)
        let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
        let pointer_in_vp = pointer_pos.map(|p| viewport_rect.contains(p)).unwrap_or(false);
        let mut mid_pan_dy = 0.0_f32;
        let pan_delta_key = egui::Id::new("void_mid_pan_delta");
        let pan_target_key = egui::Id::new("void_mid_pan_target_id");
        let my_lyr_id = egui::Id::new("void_mid_pan_sa").with("spicy_karaoke_lyrics");
        if let Some(pan) = ctx.data(|d| d.get_temp::<crate::ui::AnchoredMidPan>(pan_delta_key)) {
            let locked = ctx
                .data(|d| d.get_temp::<Option<egui::Id>>(pan_target_key))
                .flatten();
            let layer_ok = pan
                .layer
                .filter(|l| l.order != egui::Order::Tooltip)
                .map_or(true, |l| l == ui.layer_id());
            let should_claim = match locked {
                Some(id) => id == my_lyr_id,
                None => layer_ok && viewport_rect.contains(pan.anchor),
            };
            if should_claim {
                if locked.is_none() {
                    ctx.data_mut(|d| d.insert_temp(pan_target_key, Some(my_lyr_id)));
                }
                mid_pan_dy = pan.delta.y;
                ctx.data_mut(|d| d.remove_temp::<crate::ui::AnchoredMidPan>(pan_delta_key));
            }
        }
        let wheel_dy = if pointer_in_vp {
            ctx.input(|i| {
                if i.raw_scroll_delta.y.abs() > 0.05 {
                    i.raw_scroll_delta.y
                } else {
                    i.smooth_scroll_delta.y
                }
            })
        } else {
            0.0
        };
        if mid_pan_dy.abs() > 0.001 || wheel_dy.abs() > 0.05 {
            if self.manual_cooldown <= 0.0 {
                self.manual_target_y = self.camera_y;
            }
            self.manual_cooldown = 4.5;
            self.manual_target_y =
                (self.manual_target_y - mid_pan_dy - wheel_dy * 1.65).clamp(0.0, max_cam);
            for m in &mut self.motions {
                m.stagger_delay = 0.0;
            }
        }
        if self.manual_cooldown > 0.0 {
            self.manual_cooldown = (self.manual_cooldown - dt).max(0.0);
        }

        let mut animating = interlude_anim;
        if !self.positions_initialized && !measured.is_empty() {
            if is_synced && focus_idx < measured.len() {
                let focus_center = if interlude_now.is_some() {
                    interlude_base_y
                        .map(|iy| iy + (interlude_row_h * self.interlude_expand) * 0.5)
                        .unwrap_or_else(|| {
                            measured[focus_idx].base_y + measured[focus_idx].block_h * 0.5
                        })
                } else {
                    measured[focus_idx].base_y + measured[focus_idx].block_h * 0.5
                };
                self.camera_y = (focus_center - anchor_offset).clamp(0.0, max_cam);
                self.manual_target_y = self.camera_y;
                self.camera_vel = 0.0;
            }
            for (i, m) in self.motions.iter_mut().enumerate() {
                m.y_pos = measured[i].base_y - self.camera_y;
                m.y_vel = 0.0;
                m.stagger_delay = 0.0;
            }
            self.positions_initialized = true;
        }
        let mut out_camera_vel = 0.0_f32;
        if is_synced && self.manual_cooldown <= 0.0 && focus_idx < measured.len() {
            let focus_center = if interlude_now.is_some() {
                interlude_base_y
                    .map(|iy| iy + (interlude_row_h * self.interlude_expand) * 0.5)
                    .unwrap_or_else(|| {
                        measured[focus_idx].base_y + measured[focus_idx].block_h * 0.5
                    })
            } else {
                measured[focus_idx].base_y + measured[focus_idx].block_h * 0.5
            };
            let target_cam = (focus_center - anchor_offset).clamp(0.0, max_cam);
            let omega = 6.2_f32;
            let diff = target_cam - self.camera_y;
            if diff.abs() > 0.25 || self.camera_vel.abs() > 0.4 {
                let acc = omega * omega * diff - 2.0 * omega * self.camera_vel;
                self.camera_vel += acc * dt;
                self.camera_y = (self.camera_y + self.camera_vel * dt).clamp(0.0, max_cam);
                out_camera_vel = self.camera_vel;
                animating = true;
            } else {
                self.camera_y = target_cam;
                self.camera_vel = 0.0;
            }
        } else {
            self.manual_target_y = self.manual_target_y.clamp(0.0, max_cam);
            let diff = self.manual_target_y - self.camera_y;
            if diff.abs() > 0.25 {
                self.camera_y = (self.camera_y + diff * (1.0 - (-16.0 * dt).exp())).clamp(0.0, max_cam);
                out_camera_vel = diff * 14.0;
                animating = true;
            } else {
                self.camera_y = self.manual_target_y;
            }
            self.camera_vel = 0.0;
        }
        let camera_vel = out_camera_vel.clamp(-2800.0, 2800.0);

        // Initialize or step per-line springs (with cascade stagger delay!)
        for (i, m) in self.motions.iter_mut().enumerate() {
            let target_y = measured[i].base_y - self.camera_y;
            let is_active = active_idx == Some(i);
            let target_focus = if is_active { 1.0 } else { 0.0 };

            if self.manual_cooldown > 0.0 || !is_synced {
                m.y_pos = target_y;
                m.y_vel = 0.0;
            } else if self.transition_elapsed >= m.stagger_delay {
                let omega = 6.8_f32;
                let diff = target_y - m.y_pos;
                if diff.abs() > 0.20 || m.y_vel.abs() > 0.35 {
                    let acc = omega * omega * diff - 2.0 * omega * m.y_vel;
                    m.y_vel += acc * dt;
                    m.y_pos += m.y_vel * dt;
                    animating = true;
                } else {
                    m.y_pos = target_y;
                    m.y_vel = 0.0;
                }
            } else {
                animating = true;
            }

            let f_omega = 9.5_f32;
            let f_diff = target_focus - m.focus;
            if f_diff.abs() > 0.004 || m.focus_vel.abs() > 0.01 {
                let acc = f_omega * f_omega * f_diff - 2.0 * f_omega * m.focus_vel;
                m.focus_vel += acc * dt;
                m.focus = (m.focus + m.focus_vel * dt).clamp(0.0, 1.0);
                animating = true;
            } else {
                m.focus = target_focus;
                m.focus_vel = 0.0;
            }
        }

        // Interaction pass (hover + click-to-seek)
        let mut clicked_seek_secs: Option<f64> = None;
        let top_origin = viewport_rect.top();

        for i in 0..line_count {
            let ml = &measured[i];
            let m = &mut self.motions[i];
            let row_top = top_origin + m.y_pos;
            let row_rect = Rect::from_min_size(
                Pos2::new(col_left, row_top),
                Vec2::new(max_col_w, ml.block_h),
            );
            if row_rect.bottom() < viewport_rect.top() - 160.0
                || row_rect.top() > viewport_rect.bottom() + 160.0
            {
                m.hover_t = 0.0;
                continue;
            }

            let sense = if is_synced {
                Sense::click()
            } else {
                Sense::hover()
            };
            let resp = ui.interact(row_rect, ui.make_persistent_id(("sp_k_row", i)), sense);
            if is_synced {
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    clicked_seek_secs =
                        Some((docs.lines[i].time_secs + docs.user_offset_secs).max(0.0));
                    self.manual_cooldown = 0.0;
                }
            }
            let target_h = if resp.hovered() { 1.0_f32 } else { 0.0_f32 };
            let h_alpha = 1.0 - (-12.0 * dt).exp();
            if (m.hover_t - target_h).abs() > 0.005 {
                m.hover_t += (target_h - m.hover_t) * h_alpha;
                animating = true;
            } else {
                m.hover_t = target_h;
            }
        }

        // Bucket visible lines for SpicyLyrics 5-pass GPU blur + letter-glow rendering
        let mut blur_buckets: [Vec<usize>; 3] = [Vec::new(), Vec::new(), Vec::new()]; // [far, mid, near]
        let mut active_indices: Vec<usize> = Vec::new();
        let mut hovered_indices: Vec<usize> = Vec::new();

        for i in 0..line_count {
            let ml = &measured[i];
            let m = &self.motions[i];
            let row_top = top_origin + m.y_pos;
            if row_top + ml.block_h < viewport_rect.top() - 160.0
                || row_top > viewport_rect.bottom() + 160.0
            {
                continue;
            }
            let is_active = active_idx == Some(i);
            if is_active || m.focus > 0.04 {
                active_indices.push(i);
            } else if m.hover_t > 0.12 {
                hovered_indices.push(i);
            } else if !is_synced {
                hovered_indices.push(i);
            } else {
                let dist = active_idx
                    .or_else(|| interlude_now.map(|(idx, _, _)| idx))
                    .map(|a| (i as isize - a as isize).unsigned_abs())
                    .unwrap_or(i.min(3));
                match dist {
                    0 | 1 => blur_buckets[2].push(i),
                    2 => blur_buckets[1].push(i),
                    _ => blur_buckets[0].push(i),
                }
            }
        }

        // Compute inactive line opacity (matching SpicyLyrics depth hierarchy + anticipation ramp)
        let inactive_alpha_for = |i: usize, m: &SpicyLineMotion, row_center_y: f32| -> f32 {
            let edge_m = viewport_edge_mask(row_center_y, viewport_rect);
            if !is_synced {
                return (0.88 + m.hover_t * 0.12) * edge_m;
            }
            let is_sung = adj_time >= docs.lines[i].time_secs;
            let dist = active_idx
                .or_else(|| interlude_now.map(|(idx, _, _)| idx))
                .map(|a| (i as isize - a as isize).unsigned_abs())
                .unwrap_or(i.min(3));
            let mut base_a = if is_sung {
                match dist {
                    0 | 1 => 0.28,
                    2 => 0.21,
                    _ => 0.15,
                }
            } else {
                match dist {
                    0 | 1 => 0.48,
                    2 => 0.34,
                    _ => 0.22,
                }
            };
            if active_idx.map(|a| a + 1 == i).unwrap_or(false) {
                let until = docs.lines[i].time_secs - adj_time;
                if (0.0..=0.35).contains(&until) {
                    let ant = (1.0 - until / 0.35) as f32;
                    base_a = (base_a + 0.14 * ant).min(0.62);
                }
            }
            ((base_a + (0.94 - base_a) * m.hover_t) * edge_m).clamp(0.0, 1.0)
        };

        let painter = ui.painter_at(viewport_rect);

        // Pass 1..3: Blurred inactive lines (real GPU Gaussian blur FBO passes!)
        let bucket_radii = [4.6_f32, 2.6_f32, 1.15_f32];
        if perf_mode {
            for bucket in &blur_buckets {
                for &i in bucket {
                    let ml = &measured[i];
                    let m = &self.motions[i];
                    let row_top = top_origin + m.y_pos;
                    let row_rect = Rect::from_min_size(
                        Pos2::new(col_left, row_top),
                        Vec2::new(max_col_w, ml.block_h),
                    );
                    let a = inactive_alpha_for(i, m, row_rect.center().y);
                    paint_static_measured_line(
                        &painter,
                        row_rect,
                        h_inset,
                        row_top,
                        line_step_h,
                        bg_step_h,
                        &docs.lines[i],
                        ml,
                        ink_rgb,
                        a,
                    );
                }
            }
        } else {
            for (b_idx, bucket) in blur_buckets.iter().enumerate() {
                if bucket.is_empty() {
                    continue;
                }
                emit_begin_offscreen_layer(&painter, viewport_rect);
                for &i in bucket {
                    let ml = &measured[i];
                    let m = &self.motions[i];
                    let row_top = top_origin + m.y_pos;
                    let row_rect = Rect::from_min_size(
                        Pos2::new(col_left, row_top),
                        Vec2::new(max_col_w, ml.block_h),
                    );
                    let edge_m = viewport_edge_mask(row_rect.center().y, viewport_rect);
                    let mut a = inactive_alpha_for(i, m, row_rect.center().y);
                    if edge_m > 0.01 {
                        // Edge mask is applied in the GPU composite pass
                        a = (a / edge_m).clamp(0.0, 1.0);
                    }
                    paint_static_measured_line(
                        &painter,
                        row_rect,
                        h_inset,
                        row_top,
                        line_step_h,
                        bg_step_h,
                        &docs.lines[i],
                        ml,
                        ink_rgb,
                        a,
                    );
                }
                emit_composite_blurred_layer(&painter, viewport_rect, bucket_radii[b_idx], 1.0, false);
            }
        }

        // Hovered / Static crisp inactive lines
        for &i in &hovered_indices {
            let ml = &measured[i];
            let m = &self.motions[i];
            let row_top = top_origin + m.y_pos;
            let row_rect = Rect::from_min_size(
                Pos2::new(col_left, row_top),
                Vec2::new(max_col_w, ml.block_h),
            );
            let a = inactive_alpha_for(i, m, row_rect.center().y);
            paint_static_measured_line(
                &painter,
                row_rect,
                h_inset,
                row_top,
                line_step_h,
                bg_step_h,
                &docs.lines[i],
                ml,
                ink_rgb,
                a,
            );
        }

        let interlude_draw_box: Option<(usize, f64, f64, Rect, Rect)> = if self.interlude_expand > 0.06
        {
            if let (Some(inter_idx), Some((gap_s, gap_e))) = (
                self.interlude_slot_idx,
                interlude_now
                    .map(|(_, s, e)| (s, e))
                    .or(self.last_interlude_timing),
            ) {
                if inter_idx < measured.len() && inter_idx < self.motions.len() {
                    if inter_idx > 0 {
                        let prev_bottom = top_origin
                            + self.motions[inter_idx - 1].y_pos
                            + measured[inter_idx - 1].block_h;
                        let next_top = top_origin + self.motions[inter_idx].y_pos;
                        let avail_h = (next_top - prev_bottom).max(0.0);
                        if avail_h >= 16.0 {
                            let gap_mid = (prev_bottom + next_top) * 0.5;
                            let d_rect = Rect::from_center_size(
                                Pos2::new(col_left + max_col_w * 0.5, gap_mid),
                                Vec2::new(max_col_w, interlude_row_h.min(avail_h)),
                            );
                            let clip_top = prev_bottom.max(viewport_rect.top());
                            let clip_bot = next_top.min(viewport_rect.bottom());
                            if clip_bot > clip_top + 2.0 {
                                let clip_r = Rect::from_min_max(
                                    Pos2::new(col_left, clip_top),
                                    Pos2::new(col_left + max_col_w, clip_bot),
                                );
                                Some((inter_idx, gap_s, gap_e, d_rect, clip_r))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        let next_top = top_origin + self.motions[0].y_pos;
                        let slot_cy = next_top - (line_gap + interlude_row_h * 0.5) * self.interlude_expand;
                        let d_rect = Rect::from_center_size(
                            Pos2::new(col_left + max_col_w * 0.5, slot_cy),
                            Vec2::new(max_col_w, interlude_row_h),
                        );
                        let clip_bot = next_top.min(viewport_rect.bottom());
                        if clip_bot > viewport_rect.top() + 2.0 {
                            let clip_r = Rect::from_min_max(
                                Pos2::new(col_left, viewport_rect.top()),
                                Pos2::new(col_left + max_col_w, clip_bot),
                            );
                            Some((inter_idx, gap_s, gap_e, d_rect, clip_r))
                        } else {
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Pass 4: Real GPU letter-exact additive glow for active lines & interlude dots
        if !perf_mode && (!active_indices.is_empty() || interlude_draw_box.is_some()) {
            emit_begin_offscreen_layer(&painter, viewport_rect);
            if let Some((inter_idx, gap_s, gap_e, d_rect, clip_r)) = interlude_draw_box {
                let clip_p = painter.with_clip_rect(clip_r);
                paint_interlude_dots(
                    &clip_p,
                    d_rect,
                    h_inset,
                    docs.lines[inter_idx].opposite_aligned,
                    base_sz,
                    adj_time,
                    gap_s,
                    gap_e,
                    ink_rgb,
                    self.interlude_expand,
                    true,
                );
            }
            for &i in &active_indices {
                let ml = &measured[i];
                let m = &self.motions[i];
                let row_top = top_origin + m.y_pos;
                let row_rect = Rect::from_min_size(
                    Pos2::new(col_left, row_top),
                    Vec2::new(max_col_w, ml.block_h),
                );
                if ml.is_pure_dots {
                    paint_interlude_dots(
                        &painter,
                        row_rect,
                        h_inset,
                        docs.lines[i].opposite_aligned,
                        base_sz,
                        adj_time,
                        docs.lines[i].time_secs,
                        docs.lines[i].end_secs.max(docs.lines[i].time_secs + 1.5),
                        ink_rgb,
                        1.0,
                        true,
                    );
                } else {
                    paint_active_measured_line(
                        &painter,
                        row_rect,
                        h_inset,
                        row_top,
                        line_step_h,
                        bg_step_h,
                        base_sz,
                        bg_sz,
                        &docs.lines[i],
                        ml,
                        adj_time,
                        m.focus,
                        ink_rgb,
                        1.0,
                        true,
                    );
                }
            }
            emit_composite_blurred_layer(&painter, viewport_rect, 10.5, 0.58, true);
        }

        // Pass 5: Crisp Foreground active lines + active interlude dots
        if let Some((inter_idx, gap_s, gap_e, d_rect, clip_r)) = interlude_draw_box {
            let edge_m = viewport_edge_mask(d_rect.center().y, viewport_rect);
            let clip_p = painter.with_clip_rect(clip_r);
            paint_interlude_dots(
                &clip_p,
                d_rect,
                h_inset,
                docs.lines[inter_idx].opposite_aligned,
                base_sz,
                adj_time,
                gap_s,
                gap_e,
                ink_rgb,
                edge_m * self.interlude_expand,
                false,
            );
            animating = true;
        } else if interlude_now.is_some() {
            animating = true;
        }

        for &i in &active_indices {
            let ml = &measured[i];
            let m = &self.motions[i];
            let row_top = top_origin + m.y_pos;
            let row_rect = Rect::from_min_size(
                Pos2::new(col_left, row_top),
                Vec2::new(max_col_w, ml.block_h),
            );
            let edge_m = viewport_edge_mask(row_rect.center().y, viewport_rect);
            if ml.is_pure_dots {
                paint_interlude_dots(
                    &painter,
                    row_rect,
                    h_inset,
                    docs.lines[i].opposite_aligned,
                    base_sz,
                    adj_time,
                    docs.lines[i].time_secs,
                    docs.lines[i].end_secs.max(docs.lines[i].time_secs + 1.5),
                    ink_rgb,
                    edge_m,
                    false,
                );
            } else {
                paint_active_measured_line(
                    &painter,
                    row_rect,
                    h_inset,
                    row_top,
                    line_step_h,
                    bg_step_h,
                    base_sz,
                    bg_sz,
                    &docs.lines[i],
                    ml,
                    adj_time,
                    m.focus,
                    ink_rgb,
                    edge_m,
                    false,
                );
            }
            animating = true;
        }

        // Attribution footer below the last line
        if let Some(ref attr) = docs.attribution {
            let foot_y = top_origin
                + measured
                    .last()
                    .and_then(|_| self.motions.last().map(|m| m.y_pos))
                    .unwrap_or(0.0)
                + measured.last().map(|ml| ml.block_h).unwrap_or(0.0)
                + 28.0;
            if foot_y < viewport_rect.bottom() && foot_y > viewport_rect.top() - 40.0 {
                let foot_r = Rect::from_min_size(
                    Pos2::new(col_left + h_inset, foot_y),
                    Vec2::new(max_col_w - h_inset * 2.0, 44.0),
                );
                let mut f_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(foot_r)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                f_ui.label(
                    RichText::new(format!("Lyrics • {}", attr.provider_label))
                        .size(11.0)
                        .color(Color32::from_rgba_unmultiplied(ink_rgb[0], ink_rgb[1], ink_rgb[2], 115)),
                );
                if let Some((ref up_name, ref up_url)) = attr.uploader {
                    f_ui.horizontal(|ui| {
                        let _ = ui.hyperlink_to(
                            RichText::new(format!("Uploaded by {up_name}"))
                                .size(10.5)
                                .color(Color32::from_rgba_unmultiplied(ink_rgb[0], ink_rgb[1], ink_rgb[2], 145)),
                            up_url,
                        );
                        if let Some((ref mk_name, ref mk_url)) = attr.maker {
                            ui.label(
                                RichText::new("•")
                                    .size(10.5)
                                    .color(Color32::from_rgba_unmultiplied(ink_rgb[0], ink_rgb[1], ink_rgb[2], 115)),
                            );
                            let _ = ui.hyperlink_to(
                                RichText::new(format!("Sync by {mk_name}"))
                                    .size(10.5)
                                    .color(Color32::from_rgba_unmultiplied(ink_rgb[0], ink_rgb[1], ink_rgb[2], 145)),
                                mk_url,
                            );
                        }
                    });
                }
            }
        }

        // Manual scroll "Back to current line" floating pill
        if is_synced && self.manual_cooldown > 0.0 {
            let pill_rect = Rect::from_center_size(
                Pos2::new(viewport_rect.center().x, viewport_rect.bottom() - 24.0),
                Vec2::new(192.0, 32.0),
            );
            let resp = ui
                .interact(pill_rect, ui.make_persistent_id("sp_k_snap_pill"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let bg_a = if resp.hovered() { 195 } else { 145 };
            ui.painter().rect_filled(
                pill_rect,
                CornerRadius::same(16),
                Color32::from_rgba_unmultiplied(18, 19, 26, bg_a),
            );
            ui.painter().rect_stroke(
                pill_rect,
                CornerRadius::same(16),
                Stroke::new(
                    1.0_f32,
                    if resp.hovered() {
                        accent
                    } else {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 42)
                    },
                ),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                pill_rect.center(),
                Align2::CENTER_CENTER,
                back_to_current_label,
                FontId::proportional(12.0),
                Color32::WHITE,
            );
            if resp.clicked() {
                self.manual_cooldown = 0.0;
                self.camera_vel = 0.0;
                animating = true;
            }
        }

        SpicyKaraokeOutput {
            clicked_seek_secs,
            animating,
            camera_vel,
        }
    }
}

fn effective_line_spans(line: &LyricLine, next_ts: f64, is_synced: bool) -> Vec<LyricWordSpan> {
    if !line.word_spans.is_empty() {
        return line.word_spans.clone();
    }
    if line.text.trim().is_empty() || line.text.trim() == "• • •" {
        return Vec::new();
    }
    if is_synced {
        crate::lyrics::synthesize_proportional_word_spans(
            &line.text,
            line.time_secs,
            line.end_secs.max(next_ts),
        )
    } else {
        crate::lyrics::synthesize_proportional_word_spans(&line.text, 0.0, 1.0)
    }
}

fn split_overlong_spans(
    painter: &Painter,
    spans: &[LyricWordSpan],
    font_id: &FontId,
    wrap_w: f32,
) -> Vec<LyricWordSpan> {
    if spans.is_empty() {
        return Vec::new();
    }
    let measure_w = |txt: &str| -> f32 {
        painter
            .layout_no_wrap(txt.to_string(), font_id.clone(), Color32::PLACEHOLDER)
            .size()
            .x
    };
    let mut out = Vec::with_capacity(spans.len());
    let mut grp: Vec<&LyricWordSpan> = Vec::new();
    for sp in spans {
        grp.push(sp);
        if !sp.is_part_of_word {
            let grp_w: f32 = grp.iter().map(|s| measure_w(&s.text)).sum();
            if grp_w <= wrap_w {
                out.extend(grp.drain(..).cloned());
            } else {
                for gsp in grp.drain(..) {
                    if measure_w(&gsp.text) <= wrap_w || gsp.text.chars().count() <= 1 {
                        out.push(gsp.clone());
                        continue;
                    }
                    let total_chars = gsp.text.chars().count().max(1) as f64;
                    let dt = gsp.end_secs - gsp.start_secs;
                    let mut cur = String::new();
                    let mut start_ch = 0usize;
                    let mut cur_ch = 0usize;
                    for ch in gsp.text.chars() {
                        let cand = format!("{cur}{ch}");
                        if !cur.is_empty() && measure_w(&cand) > wrap_w {
                            let s0 = gsp.start_secs + dt * (start_ch as f64 / total_chars);
                            let s1 = gsp.start_secs + dt * (cur_ch as f64 / total_chars);
                            out.push(LyricWordSpan {
                                start_secs: s0,
                                end_secs: s1.max(s0 + 0.01),
                                text: std::mem::take(&mut cur),
                                is_part_of_word: false,
                            });
                            start_ch = cur_ch;
                        }
                        cur.push(ch);
                        cur_ch += 1;
                    }
                    if !cur.is_empty() {
                        let s0 = gsp.start_secs + dt * (start_ch as f64 / total_chars);
                        out.push(LyricWordSpan {
                            start_secs: s0,
                            end_secs: gsp.end_secs.max(s0 + 0.01),
                            text: cur,
                            is_part_of_word: gsp.is_part_of_word,
                        });
                    }
                }
            }
        }
    }
    if !grp.is_empty() {
        out.extend(grp.into_iter().cloned());
    }
    out
}

fn layout_span_rows(
    painter: &Painter,
    spans: &[LyricWordSpan],
    font_id: &FontId,
    wrap_w: f32,
) -> Vec<VisualSpanRow> {
    let all_galleys: Vec<Arc<Galley>> = spans
        .iter()
        .map(|s| painter.layout_no_wrap(s.text.clone(), font_id.clone(), Color32::PLACEHOLDER))
        .collect();

    let mut word_groups: Vec<Vec<usize>> = Vec::new();
    let mut cur_grp: Vec<usize> = Vec::new();
    for (idx, sp) in spans.iter().enumerate() {
        cur_grp.push(idx);
        if !sp.is_part_of_word {
            word_groups.push(std::mem::take(&mut cur_grp));
        }
    }
    if !cur_grp.is_empty() {
        word_groups.push(cur_grp);
    }

    let mut raw_rows: Vec<Vec<usize>> = Vec::new();
    let mut cur_row: Vec<usize> = Vec::new();
    let mut cur_w = 0.0_f32;
    for grp in word_groups {
        let grp_w: f32 = grp.iter().map(|&i| all_galleys[i].size().x).sum();
        if !cur_row.is_empty() && cur_w + grp_w > wrap_w {
            raw_rows.push(std::mem::take(&mut cur_row));
            cur_w = 0.0;
        }
        cur_row.extend(grp);
        cur_w += grp_w;
    }
    if !cur_row.is_empty() {
        raw_rows.push(cur_row);
    }

    raw_rows
        .into_iter()
        .map(|indices| {
            let mut xs = Vec::with_capacity(indices.len());
            let mut ws = Vec::with_capacity(indices.len());
            let mut galleys = Vec::with_capacity(indices.len());
            let mut x = 0.0_f32;
            for &si in &indices {
                let g = Arc::clone(&all_galleys[si]);
                let w = g.size().x;
                xs.push(x);
                ws.push(w);
                galleys.push(g);
                x += w;
            }
            VisualSpanRow {
                indices,
                galleys,
                xs,
                ws,
                row_w: x,
            }
        })
        .collect()
}

#[inline]
fn spicy_ink(ink_rgb: [u8; 3], alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        ink_rgb[0],
        ink_rgb[1],
        ink_rgb[2],
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

#[inline]
fn viewport_edge_mask(y: f32, viewport: Rect) -> f32 {
    let h = viewport.height().max(1.0);
    let rel = ((y - viewport.top()) / h).clamp(0.0, 1.0);
    let top_u = (rel / 0.13).clamp(0.0, 1.0);
    let bot_u = ((1.0 - rel) / 0.17).clamp(0.0, 1.0);
    let ts = top_u * top_u * (3.0 - 2.0 * top_u);
    let bs = bot_u * bot_u * (3.0 - 2.0 * bot_u);
    ts * bs
}

#[allow(clippy::too_many_arguments)]
fn paint_static_measured_line(
    painter: &Painter,
    row_rect: Rect,
    h_inset: f32,
    top_y: f32,
    line_step_h: f32,
    bg_step_h: f32,
    line: &LyricLine,
    ml: &MeasuredLine,
    ink_rgb: [u8; 3],
    alpha: f32,
) {
    if alpha <= 0.005 {
        return;
    }
    let col = spicy_ink(ink_rgb, alpha);
    for (r_i, vrow) in ml.lead_rows.iter().enumerate() {
        let yc = top_y + (r_i as f32 + 0.5) * line_step_h;
        let row_start_x = if line.opposite_aligned {
            (row_rect.right() - h_inset - vrow.row_w).max(row_rect.left() + h_inset)
        } else {
            row_rect.left() + h_inset
        };
        for k in 0..vrow.indices.len() {
            let g = Arc::clone(&vrow.galleys[k]);
            let pos = Pos2::new(row_start_x + vrow.xs[k], yc - g.size().y * 0.5);
            painter.galley(pos, g, col);
        }
    }
    if !ml.bg_rows.is_empty() {
        let bg_col = spicy_ink(ink_rgb, alpha * 0.72);
        let bg_top = top_y + ml.lead_h + 5.0;
        for (r_i, vrow) in ml.bg_rows.iter().enumerate() {
            let yc = bg_top + (r_i as f32 + 0.5) * bg_step_h;
            let row_start_x = if line.opposite_aligned {
                (row_rect.right() - h_inset - vrow.row_w).max(row_rect.left() + h_inset)
            } else {
                row_rect.left() + h_inset
            };
            for k in 0..vrow.indices.len() {
                let g = Arc::clone(&vrow.galleys[k]);
                let pos = Pos2::new(row_start_x + vrow.xs[k], yc - g.size().y * 0.5);
                painter.galley(pos, g, bg_col);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_active_measured_line(
    painter: &Painter,
    row_rect: Rect,
    h_inset: f32,
    top_y: f32,
    line_step_h: f32,
    bg_step_h: f32,
    base_sz: f32,
    bg_sz: f32,
    line: &LyricLine,
    ml: &MeasuredLine,
    adj_time: f64,
    focus: f32,
    ink_rgb: [u8; 3],
    edge_mask: f32,
    glow_pass: bool,
) {
    paint_active_rows_group(
        painter,
        row_rect,
        h_inset,
        top_y,
        line_step_h,
        base_sz,
        line.opposite_aligned,
        false,
        &ml.spans,
        &ml.lead_rows,
        adj_time,
        focus,
        ink_rgb,
        edge_mask,
        glow_pass,
    );
    if !ml.bg_rows.is_empty() {
        paint_active_rows_group(
            painter,
            row_rect,
            h_inset,
            top_y + ml.lead_h + 5.0,
            bg_step_h,
            bg_sz,
            line.opposite_aligned,
            true,
            &ml.bg_spans,
            &ml.bg_rows,
            adj_time,
            focus,
            ink_rgb,
            edge_mask,
            glow_pass,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_active_rows_group(
    painter: &Painter,
    row_rect: Rect,
    h_inset: f32,
    top_y: f32,
    line_step_h: f32,
    base_sz: f32,
    opposite_aligned: bool,
    is_bg: bool,
    spans: &[LyricWordSpan],
    visual_rows: &[VisualSpanRow],
    adj_time: f64,
    focus: f32,
    ink_rgb: [u8; 3],
    edge_mask: f32,
    glow_pass: bool,
) {
    let scale = 1.0 + 0.045 * focus;
    let eff_sz = base_sz * scale;
    let lit_peak = if is_bg { 0.72 } else { 1.0 };
    let lit_rest = if is_bg { 0.24 } else { 0.28 };
    let alpha_lit = (lit_rest + (lit_peak - lit_rest) * focus) * edge_mask;
    let alpha_dim = (if is_bg { 0.26 } else { 0.38 }) * edge_mask;
    let fade_w = (eff_sz * 1.45).max(20.0);
    let half_fade = fade_w * 0.5;

    for (vr_i, vrow) in visual_rows.iter().enumerate() {
        let m = vrow.indices.len();
        if m == 0 {
            continue;
        }
        let y_center = top_y + (vr_i as f32 + 0.5) * line_step_h;
        let scaled_row_w = vrow.row_w * scale;
        let row_start_x = if opposite_aligned {
            (row_rect.right() - h_inset - scaled_row_w).max(row_rect.left() + h_inset)
        } else {
            row_rect.left() + h_inset
        };

        // Pass 1: continuous per-word sweep edge
        let mut raw_edges = vec![-1.0e6_f32; m];
        let mut reached = -1.0e6_f32;
        let mut carried = -1.0e6_f32;

        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let sx = vrow.xs[k] * scale;
            let sw = vrow.ws[k] * scale;
            let is_row_end = k + 1 == m;
            let char_len = sp.text.trim().chars().count();
            let reach = if is_row_end {
                1.0
            } else if char_len <= 2 {
                0.50
            } else {
                0.25
            };
            let start = sx - half_fade;
            let from = if k == 0 { start } else { start.max(carried) };
            let to = from.max(sx + sw + fade_w * reach - half_fade);
            carried = to;

            let at = if adj_time >= sp.end_secs {
                let lit_end = sx + sw + half_fade;
                if is_row_end && to < lit_end {
                    let rush = ((adj_time - sp.end_secs) / 0.45).clamp(0.0, 1.0) as f32;
                    to + (lit_end - to) * rush
                } else {
                    to
                }
            } else if adj_time > sp.start_secs {
                let share =
                    ((adj_time - sp.start_secs) / (sp.end_secs - sp.start_secs).max(0.025))
                        .clamp(0.0, 1.0) as f32;
                from + (to - from) * share
            } else {
                -1.0e6
            };
            raw_edges[k] = at;
            if at > reached {
                reached = at;
            }
        }

        // Pass 2: carry forward sung light & spill trailing fade smoothly onto next word
        let mut final_edges = vec![-1.0e6_f32; m];
        let mut before = -1.0e6_f32;
        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let at = raw_edges[k];
            final_edges[k] = if adj_time >= sp.end_secs {
                reached
            } else if adj_time <= sp.start_secs {
                before
            } else {
                at
            };
            if at > before {
                before = at;
            }
        }

        // Compute cohesive per-word timing so connected syllables bounce & settle together
        let mut word_starts = vec![0.0_f64; m];
        let mut word_ends = vec![0.0_f64; m];
        let mut grp_start_idx = 0usize;
        while grp_start_idx < m {
            let mut grp_end_idx = grp_start_idx;
            while grp_end_idx + 1 < m && spans[vrow.indices[grp_end_idx]].is_part_of_word {
                grp_end_idx += 1;
            }
            let ws = spans[vrow.indices[grp_start_idx]].start_secs;
            let we = spans[vrow.indices[grp_end_idx]].end_secs;
            for idx in grp_start_idx..=grp_end_idx {
                word_starts[idx] = ws;
                word_ends[idx] = we;
            }
            grp_start_idx = grp_end_idx + 1;
        }

        // Render each word/syllable
        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let wx = row_start_x + vrow.xs[k] * scale;
            let edge_screen_x = row_start_x + final_edges[k];
            let w_start = word_starts[k];
            let w_end = word_ends[k];
            let w_dur = (w_end - w_start).max(0.03);
            let bounce = spicy_word_bounce(adj_time, w_start, w_end);

            if glow_pass {
                // Keep sung words on the active line softly glowing while actively singing word peaks at 1.0
                let singing_now = adj_time > w_start - 0.04 && adj_time < w_end + 0.28;
                let already_sung = adj_time >= w_end + 0.28;
                if (!singing_now && !already_sung) || sp.text.trim().is_empty() {
                    continue;
                }
                let glow_env = if adj_time >= w_end + 0.28 {
                    0.38
                } else {
                    let u = ((adj_time - w_start) / w_dur).clamp(0.0, 1.0) as f32;
                    if u < 0.16 {
                        u / 0.16
                    } else if adj_time <= w_end {
                        1.0
                    } else {
                        ((1.0 - (adj_time - w_end) / 0.28) as f32).clamp(0.38, 1.0)
                    }
                };
                if glow_env > 0.02 {
                    let g_boost = if w_dur >= 0.55 { 1.0 } else { 0.72 };
                    paint_letter_span(
                        painter,
                        sp,
                        wx,
                        y_center,
                        eff_sz,
                        focus,
                        bounce,
                        edge_screen_x,
                        half_fade,
                        ink_rgb,
                        glow_env * g_boost * focus,
                        0.0,
                        true,
                    );
                }
            } else {
                paint_letter_span(
                    painter,
                    sp,
                    wx,
                    y_center,
                    eff_sz,
                    focus,
                    bounce,
                    edge_screen_x,
                    half_fade,
                    ink_rgb,
                    alpha_lit,
                    alpha_dim,
                    false,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_swept_galley(
    painter: &Painter,
    draw_pos: Pos2,
    word_left: f32,
    word_right: f32,
    word_top: f32,
    word_bottom: f32,
    galley: Arc<Galley>,
    edge_x: f32,
    half_fade: f32,
    ink_rgb: [u8; 3],
    alpha_lit: f32,
    alpha_dim: f32,
) {
    let fade_l = edge_x - half_fade;
    let fade_r = edge_x + half_fade;

    if fade_l >= word_right + 1.0 {
        painter.galley(draw_pos, galley, spicy_ink(ink_rgb, alpha_lit));
        return;
    }
    if fade_r <= word_left - 1.0 {
        if alpha_dim > 0.005 {
            painter.galley(draw_pos, galley, spicy_ink(ink_rgb, alpha_dim));
        }
        return;
    }

    let base_clip = painter.clip_rect();
    let y_min = word_top - 10.0;
    let y_max = word_bottom + 10.0;

    let left_end = fade_l.min(word_right + 2.0);
    if left_end > word_left - 2.0 {
        let c = Rect::from_min_max(Pos2::new(word_left - 2.0, y_min), Pos2::new(left_end, y_max))
            .intersect(base_clip);
        if c.width() > 0.05 {
            painter
                .with_clip_rect(c)
                .galley(draw_pos, Arc::clone(&galley), spicy_ink(ink_rgb, alpha_lit));
        }
    }

    let band_l = fade_l.max(word_left - 2.0);
    let band_r = fade_r.min(word_right + 2.0);
    if band_r > band_l + 0.05 {
        const SLICES: usize = 14;
        let step = (band_r - band_l) / (SLICES as f32);
        let fade_span = (fade_r - fade_l).max(1.0);
        for s in 0..SLICES {
            let x0 = band_l + (s as f32) * step;
            let x1 = if s + 1 == SLICES { band_r } else { x0 + step };
            let xm = (x0 + x1) * 0.5;
            let u = ((xm - fade_l) / fade_span).clamp(0.0, 1.0);
            let a = alpha_lit + (alpha_dim - alpha_lit) * u;
            if a <= 0.004 {
                continue;
            }
            let sc = Rect::from_min_max(Pos2::new(x0, y_min), Pos2::new(x1, y_max))
                .intersect(base_clip);
            if sc.width() > 0.02 {
                painter
                    .with_clip_rect(sc)
                    .galley(draw_pos, Arc::clone(&galley), spicy_ink(ink_rgb, a));
            }
        }
    }

    if alpha_dim > 0.005 {
        let right_start = fade_r.max(word_left - 2.0);
        if word_right + 2.0 > right_start {
            let c = Rect::from_min_max(
                Pos2::new(right_start, y_min),
                Pos2::new(word_right + 2.0, y_max),
            )
            .intersect(base_clip);
            if c.width() > 0.05 {
                painter
                    .with_clip_rect(c)
                    .galley(draw_pos, galley, spicy_ink(ink_rgb, alpha_dim));
            }
        }
    }
}

#[inline]
fn spicy_word_bounce(adj_time: f64, word_start: f64, word_end: f64) -> f32 {
    if adj_time <= word_start {
        return 0.0;
    }
    let dur = (word_end - word_start).max(0.08);
    if adj_time <= word_end {
        let u = ((adj_time - word_start) / dur).clamp(0.0, 1.0) as f32;
        if u < 0.28 {
            let a = u / 0.28;
            1.0 - (1.0 - a).powi(3)
        } else if u < 0.82 {
            1.0 - 0.12 * ((u - 0.28) / 0.54)
        } else {
            0.88 - 0.16 * ((u - 0.82) / 0.18)
        }
    } else {
        let ret_u = ((adj_time - word_end) / 0.28).clamp(0.0, 1.0) as f32;
        0.72 * 0.5 * (1.0 + (ret_u * std::f32::consts::PI).cos())
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_letter_span(
    painter: &Painter,
    span: &LyricWordSpan,
    word_origin_x: f32,
    y_center: f32,
    eff_sz: f32,
    focus: f32,
    word_bounce: f32,
    edge_screen_x: f32,
    half_fade: f32,
    ink_rgb: [u8; 3],
    alpha_lit: f32,
    alpha_dim: f32,
    glow_only: bool,
) {
    let chars: Vec<char> = span.text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return;
    }

    let base_font = spicy_bold_font(eff_sz);
    let mut char_xs = Vec::with_capacity(n);
    let mut char_ws = Vec::with_capacity(n);
    let mut prev_x = 0.0_f32;
    let mut byte_end = 0usize;
    for &ch in &chars {
        byte_end += ch.len_utf8();
        let pref_g = painter.layout_no_wrap(
            span.text[..byte_end].to_string(),
            base_font.clone(),
            Color32::PLACEHOLDER,
        );
        let next_x = pref_g.size().x;
        let cw = (next_x - prev_x).max(if ch.is_whitespace() { eff_sz * 0.25 } else { 1.0 });
        char_xs.push(prev_x);
        char_ws.push(cw);
        prev_x = next_x;
    }

    let dur = (span.end_secs - span.start_secs).max(0.05);
    let is_held_syllable = dur >= 0.55;
    let fade_span = (half_fade * 2.0).max(1.0);

    for i in 0..n {
        if chars[i].is_whitespace() {
            continue;
        }
        let bw = char_ws[i];
        let cx = word_origin_x + char_xs[i] + bw * 0.5;
        let raw_u = ((edge_screen_x - (cx - half_fade)) / fade_span).clamp(0.0, 1.0);
        let fill_t = raw_u * raw_u * (3.0 - 2.0 * raw_u);
        if glow_only && fill_t <= 0.05 {
            continue;
        }
        let char_alpha = alpha_dim + (alpha_lit - alpha_dim) * fill_t;

        // SpicyLyrics active-word bounce-up & smooth return to baseline when the next word starts
        let active_wave = if fill_t > 0.02 && fill_t < 0.98 {
            (fill_t * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        let wave_boost = if is_held_syllable { 0.065 } else { 0.040 };
        let lift_px =
            (-0.16 * eff_sz * word_bounce - wave_boost * eff_sz * active_wave * word_bounce.max(0.35))
                * focus;
        let pop_scale = 1.0
            + (0.055 * word_bounce
                + if is_held_syllable {
                    0.030 * active_wave * word_bounce
                } else {
                    0.0
                })
                * focus;
        let char_sz = eff_sz * pop_scale;

        let char_font = spicy_bold_font(char_sz);
        let lg = painter.layout_no_wrap(chars[i].to_string(), char_font, Color32::PLACEHOLDER);
        let lw = lg.size().x;
        let lh = lg.size().y;

        let draw_x = word_origin_x + char_xs[i] + (bw - lw) * 0.5;
        let draw_y = y_center - lh * 0.5 + lift_px;
        let draw_pos = Pos2::new(draw_x, draw_y);

        if lw > 4.0 && fill_t > 0.03 && fill_t < 0.97 && !glow_only {
            paint_swept_galley(
                painter,
                draw_pos,
                draw_x,
                draw_x + lw,
                draw_y,
                draw_y + lh,
                lg,
                edge_screen_x,
                half_fade,
                ink_rgb,
                alpha_lit,
                alpha_dim,
            );
        } else if char_alpha > 0.005 {
            painter.galley(draw_pos, lg, spicy_ink(ink_rgb, char_alpha));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_interlude_dots(
    painter: &Painter,
    rect: Rect,
    h_inset: f32,
    opposite_aligned: bool,
    base_sz: f32,
    adj_time: f64,
    gap_start: f64,
    gap_end: f64,
    ink_rgb: [u8; 3],
    edge_mask: f32,
    glow_only: bool,
) {
    let total_dur = (gap_end - gap_start).max(0.6);
    let overall = ((adj_time - gap_start) / total_dur).clamp(0.0, 1.0) as f32;
    let appear = (overall / 0.14).clamp(0.0, 1.0);
    let disappear = ((1.0 - overall) / 0.12).clamp(0.0, 1.0);
    let env = (appear.min(disappear)).clamp(0.0, 1.0);
    if env <= 0.01 {
        return;
    }

    let r_base = (base_sz * 0.20).clamp(4.5, 8.5);
    let spacing = r_base * 3.1;
    let start_x = if opposite_aligned {
        rect.right() - h_inset - spacing * 2.0 - r_base
    } else {
        rect.left() + h_inset + r_base
    };
    let cy = rect.center().y;

    for idx in 0..3 {
        let frac = ((overall * 3.0) - idx as f32).clamp(0.0, 1.0);
        if glow_only && frac <= 0.08 {
            continue;
        }
        let scale = 0.78 + 0.34 * (frac * std::f32::consts::PI).sin() + 0.12 * frac;
        let r = r_base * scale * env;
        let wave_y = -((adj_time as f32 * 2.6 + idx as f32 * 1.15).sin()) * r_base * 0.35 * env;
        let center = Pos2::new(start_x + idx as f32 * spacing, cy + wave_y);
        let a = if glow_only {
            0.85 * frac * env * edge_mask
        } else {
            (0.28 + 0.72 * frac) * env * edge_mask
        };
        painter.circle_filled(center, r, spicy_ink(ink_rgb, a));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsynced_effective_line_spans_tokenizes_words() {
        let line = LyricLine {
            time_secs: 0.0,
            end_secs: 0.0,
            text: "Every flicker settles into calm gold light".to_string(),
            word_spans: Vec::new(),
            bg_text: String::new(),
            bg_spans: Vec::new(),
            opposite_aligned: false,
            has_explicit_end: false,
        };
        let spans = effective_line_spans(&line, 10.0, false);
        assert!(spans.len() > 1, "unsynced line should tokenize into multiple words");
        let joined: String = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(joined, line.text);
    }

    #[test]
    fn split_overlong_spans_wraps_long_word_inside_bounds() {
        let ctx = egui::Context::default();
        let long_word = "supercalifragilisticexpialidociousunbrokenlongstring";
        let spans = vec![LyricWordSpan {
            start_secs: 0.0,
            end_secs: 2.0,
            text: long_word.to_string(),
            is_part_of_word: false,
        }];
        let mut split_count = 0usize;
        let mut joined = String::new();
        let mut max_piece_w = 0.0_f32;
        let wrap_w = 90.0_f32;
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let font_id = FontId::proportional(20.0);
            let pieces = split_overlong_spans(&painter, &spans, &font_id, wrap_w);
            split_count = pieces.len();
            for p in &pieces {
                joined.push_str(&p.text);
                let w = painter
                    .layout_no_wrap(p.text.clone(), font_id.clone(), Color32::WHITE)
                    .size()
                    .x;
                max_piece_w = max_piece_w.max(w);
            }
        });
        assert!(split_count > 1, "overlong word should split into multiple segments");
        assert_eq!(joined, long_word);
        assert!(max_piece_w <= wrap_w + 1.0, "piece width {max_piece_w} exceeded {wrap_w}");
    }

    #[test]
    fn layout_cache_hits_same_width_and_invalidates_on_resize() {
        let ctx = egui::Context::default();
        crate::ui::apply_font_choice(&ctx, crate::i18n::FontChoice::SoftSans);
        let docs = LyricsDocument {
            is_synced: true,
            source_label: String::new(),
            user_offset_secs: 0.0,
            attribution: None,
            lines: vec![
                LyricLine {
                    time_secs: 1.0,
                    end_secs: 3.0,
                    text: "First synced line".to_string(),
                    word_spans: Vec::new(),
                    bg_text: String::new(),
                    bg_spans: Vec::new(),
                    opposite_aligned: false,
                    has_explicit_end: true,
                },
                LyricLine {
                    time_secs: 3.5,
                    end_secs: 6.0,
                    text: "Second synced line".to_string(),
                    word_spans: Vec::new(),
                    bg_text: String::new(),
                    bg_spans: Vec::new(),
                    opposite_aligned: false,
                    has_explicit_end: true,
                },
            ],
        };
        let mut st = SpicyKaraokeState::new();
        for (frame_idx, width) in [720.0_f32, 720.0_f32, 720.0_f32, 500.0_f32]
            .into_iter()
            .enumerate()
        {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 600.0))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let _ = st.draw(
                            ui,
                            ctx,
                            &docs,
                            1,
                            1.5 + frame_idx as f64 * 0.1,
                            0.016,
                            false,
                            1.0,
                            false,
                            Color32::WHITE,
                            [255, 255, 255],
                            "Back",
                        );
                    });
                },
            );
        }
        assert_eq!(st.layout_cache_rebuilds, 2);
    }
}
