use crate::lyrics::{LyricLine, LyricWordSpan, LyricsDocument};
use crate::ui::spicy_bold_font;
use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontId, Galley, Painter, Pos2, Rect,
    RichText, Sense, Stroke, Ui, Vec2,
};
use std::collections::HashMap;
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
    row_w: f32,
}

struct MeasuredLine {
    spans: Vec<LyricWordSpan>,
    lead_rows: Vec<VisualSpanRow>,
    bg_spans: Vec<LyricWordSpan>,
    bg_rows: Vec<VisualSpanRow>,
    sub_galleys: Vec<Arc<Galley>>,
    lead_h: f32,
    bg_h: f32,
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
    show_romanization: bool,
    show_translation: bool,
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
        if let Some(ref r) = l.romanized {
            mix(r.as_bytes());
        }
        if let Some(ref t) = l.translated {
            mix(t.as_bytes());
        }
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

#[derive(Clone, Copy, Debug)]
struct ShapedChar {
    chr: char,
    base_x: f32,
    adv_w: f32,
}

#[derive(Clone, Debug)]
struct ShapedWord {
    chars: Vec<ShapedChar>,
    word_w: f32,
    word_h: f32,
}

#[derive(Default)]
struct SizedLetterBucket {
    words: HashMap<String, Arc<ShapedWord>>,
    chars: HashMap<char, Arc<Galley>>,
}

#[derive(Default)]
struct ActiveLetterCache {
    font_sig: u64,
    buckets: Vec<(i32, SizedLetterBucket)>,
}

impl ActiveLetterCache {
    fn clear(&mut self) {
        self.buckets.clear();
    }

    fn sync_font(&mut self, font_sig: u64) {
        if self.font_sig != font_sig {
            self.font_sig = font_sig;
            self.buckets.clear();
        }
    }

    fn bucket_mut(&mut self, sz_x10: i32) -> &mut SizedLetterBucket {
        if let Some(pos) = self.buckets.iter().position(|(k, _)| *k == sz_x10) {
            if pos != 0 {
                let entry = self.buckets.remove(pos);
                self.buckets.insert(0, entry);
            }
            return &mut self.buckets[0].1;
        }
        if self.buckets.len() >= 32 {
            self.buckets.pop();
        }
        self.buckets.insert(0, (sz_x10, SizedLetterBucket::default()));
        &mut self.buckets[0].1
    }

    fn shaped_word(&mut self, painter: &Painter, text: &str, eff_sz: f32) -> Arc<ShapedWord> {
        let sz_x10 = (eff_sz * 10.0).round() as i32;
        let q_sz = (sz_x10 as f32) * 0.1;
        let bucket = self.bucket_mut(sz_x10);
        if let Some(sw) = bucket.words.get(text) {
            return Arc::clone(sw);
        }
        let font_id = spicy_bold_font(q_sz);
        let shaped = Arc::new(extract_shaped_word(painter, text, &font_id));
        for ch in &shaped.chars {
            if !ch.chr.is_whitespace() && !bucket.chars.contains_key(&ch.chr) {
                let g = painter.layout_no_wrap(
                    ch.chr.to_string(),
                    font_id.clone(),
                    Color32::PLACEHOLDER,
                );
                bucket.chars.insert(ch.chr, g);
            }
        }
        bucket.words.insert(text.to_string(), Arc::clone(&shaped));
        shaped
    }

    fn char_galley(&mut self, painter: &Painter, chr: char, eff_sz: f32) -> Arc<Galley> {
        let sz_x10 = (eff_sz * 10.0).round() as i32;
        let q_sz = (sz_x10 as f32) * 0.1;
        let bucket = self.bucket_mut(sz_x10);
        if let Some(g) = bucket.chars.get(&chr) {
            return Arc::clone(g);
        }
        let g = painter.layout_no_wrap(
            chr.to_string(),
            spicy_bold_font(q_sz),
            Color32::PLACEHOLDER,
        );
        bucket.chars.insert(chr, Arc::clone(&g));
        g
    }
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
    letter_cache: ActiveLetterCache,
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
            letter_cache: ActiveLetterCache::default(),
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
        self.cached_lines.shrink_to_fit();
        self.letter_cache.clear();
        self.motions.shrink_to_fit();
    }

    pub fn on_seek(&mut self) {
        self.manual_cooldown = 0.0;
        self.camera_vel = 0.0;
        for m in &mut self.motions {
            m.stagger_delay = 0.0;
        }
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
        show_romanization: bool,
        show_translation: bool,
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
        // Reserve 10% horizontal headroom so active-line scaling + per-letter wave breathing never wraps or clips
        let wrap_w_safe = (wrap_w * 0.90).max(76.0);
        let col_left = viewport_rect.left() + ((avail_w - max_col_w) * 0.5).max(0.0);

        let is_synced = docs.is_synced;
        let raw_base_sz = (wrap_w * 0.078).clamp(
            if compact { 22.0 } else { 28.0 },
            if compact { 32.0 } else { 44.0 },
        ) * font_mul
            * if is_synced { 1.0 } else { 0.80 };
        // Quantize to 0.1px once so layout_span_rows and ActiveLetterCache share exact widths
        let base_sz = (raw_base_sz * 10.0).round() * 0.1;
        let font_id = spicy_bold_font(base_sz);
        let line_step_h = (base_sz * 1.18).max(22.0);
        let bg_sz = ((base_sz * 0.72).clamp(13.0, 29.0) * 10.0).round() * 0.1;
        let bg_font_id = spicy_bold_font(bg_sz);
        let bg_step_h = (bg_sz * 1.18).max(16.0);
        let sub_sz = (base_sz * 0.44).clamp(11.5, 17.5);
        let sub_font_id = FontId::proportional(sub_sz);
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
        let font_sig = font_metrics_signature(ctx, &font_id);
        self.letter_cache.sync_font(font_sig);
        let cache_key = LayoutCacheKey {
            lyrics_fingerprint: lyrics_fingerprint(docs),
            wrap_w_x10: (wrap_w_safe * 10.0).round() as i32,
            base_sz_x10: (base_sz * 10.0).round() as i32,
            bg_sz_x10: (bg_sz * 10.0).round() as i32,
            line_gap_x10: (line_gap * 10.0).round() as i32,
            is_synced,
            show_romanization,
            show_translation,
            font_sig,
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

                let mut sub_galleys: Vec<Arc<Galley>> = Vec::new();
                let mut sub_h = 0.0_f32;
                if !is_pure_dots {
                    if show_romanization {
                        if let Some(ref rom) = line.romanized {
                            if !rom.trim().is_empty() {
                                let g = base_painter.layout(
                                    rom.clone(),
                                    sub_font_id.clone(),
                                    Color32::PLACEHOLDER,
                                    wrap_w_safe,
                                );
                                sub_h += 4.0 + g.size().y;
                                sub_galleys.push(g);
                            }
                        }
                    }
                    if show_translation {
                        if let Some(ref tr) = line.translated {
                            if !tr.trim().is_empty() {
                                let g = base_painter.layout(
                                    tr.clone(),
                                    sub_font_id.clone(),
                                    Color32::PLACEHOLDER,
                                    wrap_w_safe,
                                );
                                sub_h += 4.0 + g.size().y;
                                sub_galleys.push(g);
                            }
                        }
                    }
                }

                let block_h = lead_h + bg_h + sub_h;
                self.cached_lines.push(MeasuredLine {
                    spans,
                    lead_rows,
                    bg_spans,
                    bg_rows,
                    sub_galleys,
                    lead_h,
                    bg_h,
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
            let jumped_far = match (self.last_active_idx, active_idx) {
                (Some(prev), Some(next)) => prev.abs_diff(next) > 1,
                _ => false,
            };
            self.last_active_idx = active_idx;
            self.transition_elapsed = 0.0;
            if jumped_far {
                // On seeks / large jumps, immediately clear stale highlight focus on old lines
                for (i, m) in self.motions.iter_mut().enumerate() {
                    if active_idx != Some(i) {
                        m.focus = 0.0;
                        m.focus_vel = 0.0;
                    }
                    m.stagger_delay = 0.0;
                }
            } else if let Some(a) = active_idx {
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

        // Bucket visible lines for SpicyLyrics 5-pass GPU blur + letter-glow rendering.
        // Smoothly crossfade entering/leaving active (and hovered) lines between their GPU blur
        // bucket and the crisp foreground layer so there is never a 1-frame blur pop.
        const FOCUS_BLUR_CROSSFADE_END: f32 = 0.45;
        const HOVER_BLUR_CROSSFADE_END: f32 = 0.35;

        let mut blur_buckets: [Vec<(usize, f32)>; 3] = [Vec::new(), Vec::new(), Vec::new()]; // [far, mid, near]
        let mut active_entries: Vec<(usize, f32)> = Vec::new();
        let mut hovered_entries: Vec<(usize, f32)> = Vec::new();

        for i in 0..line_count {
            let ml = &measured[i];
            let m = &self.motions[i];
            let row_top = top_origin + m.y_pos;
            if row_top + ml.block_h < viewport_rect.top() - 160.0
                || row_top > viewport_rect.bottom() + 160.0
            {
                continue;
            }
            let dist = active_idx
                .or_else(|| interlude_now.map(|(idx, _, _)| idx))
                .map(|a| (i as isize - a as isize).unsigned_abs())
                .unwrap_or(i.min(3));
            let bucket_idx = match dist {
                0 | 1 => 2,
                2 => 1,
                _ => 0,
            };

            let is_active = active_idx == Some(i);
            if is_active || m.focus > 0.004 {
                if perf_mode || ml.is_pure_dots {
                    active_entries.push((i, 1.0));
                } else {
                    let crisp_w = smoothstep01((m.focus / FOCUS_BLUR_CROSSFADE_END).clamp(0.0, 1.0));
                    let blur_w = 1.0 - crisp_w;
                    if crisp_w > 0.004 {
                        active_entries.push((i, crisp_w));
                    }
                    if blur_w > 0.004 {
                        blur_buckets[bucket_idx].push((i, blur_w));
                    }
                }
            } else if !is_synced {
                hovered_entries.push((i, 1.0));
            } else if m.hover_t > 0.005 {
                if perf_mode {
                    hovered_entries.push((i, 1.0));
                } else {
                    let crisp_w =
                        smoothstep01((m.hover_t / HOVER_BLUR_CROSSFADE_END).clamp(0.0, 1.0));
                    let blur_w = 1.0 - crisp_w;
                    if crisp_w > 0.004 {
                        hovered_entries.push((i, crisp_w));
                    }
                    if blur_w > 0.004 {
                        blur_buckets[bucket_idx].push((i, blur_w));
                    }
                }
            } else {
                blur_buckets[bucket_idx].push((i, 1.0));
            }
        }

        // Compute inactive line opacity (sharper depth focus hierarchy + anticipation ramp)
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
                    0 | 1 => 0.22,
                    2 => 0.13,
                    _ => 0.08,
                }
            } else {
                match dist {
                    0 | 1 => 0.32,
                    2 => 0.19,
                    _ => 0.11,
                }
            };
            if active_idx.map(|a| a + 1 == i).unwrap_or(false) {
                let until = docs.lines[i].time_secs - adj_time;
                if (0.0..=0.35).contains(&until) {
                    let ant = (1.0 - until / 0.35) as f32;
                    base_a = (base_a + 0.10 * ant).min(0.42);
                }
            }
            ((base_a + (0.92 - base_a) * m.hover_t) * edge_m).clamp(0.0, 1.0)
        };

        let painter = ui.painter_at(viewport_rect);

        // Pass 1..3: Blurred inactive lines (real GPU Gaussian blur FBO passes!)
        let bucket_radii = [5.2_f32, 3.0_f32, 1.45_f32];
        if perf_mode {
            for bucket in &blur_buckets {
                for &(i, weight) in bucket {
                    let ml = &measured[i];
                    let m = &self.motions[i];
                    let row_top = top_origin + m.y_pos;
                    let row_rect = Rect::from_min_size(
                        Pos2::new(col_left, row_top),
                        Vec2::new(max_col_w, ml.block_h),
                    );
                    let a = (inactive_alpha_for(i, m, row_rect.center().y) * weight).clamp(0.0, 1.0);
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
                for &(i, weight) in bucket {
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
                    a = (a * weight).clamp(0.0, 1.0);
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
        for &(i, weight) in &hovered_entries {
            let ml = &measured[i];
            let m = &self.motions[i];
            let row_top = top_origin + m.y_pos;
            let row_rect = Rect::from_min_size(
                Pos2::new(col_left, row_top),
                Vec2::new(max_col_w, ml.block_h),
            );
            let a = (inactive_alpha_for(i, m, row_rect.center().y) * weight).clamp(0.0, 1.0);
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
        if !perf_mode && (!active_entries.is_empty() || interlude_draw_box.is_some()) {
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
            for &(i, crisp_w) in &active_entries {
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
                        &mut self.letter_cache,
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
                        crisp_w,
                        true,
                    );
                }
            }
            emit_composite_blurred_layer(&painter, viewport_rect, 10.5, 0.78, true);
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

        for &(i, crisp_w) in &active_entries {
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
                    &mut self.letter_cache,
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
                    edge_m * crisp_w,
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
    let flush_grp = |grp: &mut Vec<&LyricWordSpan>, out: &mut Vec<LyricWordSpan>| {
        if grp.is_empty() {
            return;
        }
        let grp_w: f32 = grp.iter().map(|s| measure_w(&s.text)).sum();
        if grp_w <= wrap_w {
            out.extend(grp.drain(..).cloned());
            return;
        }
        let mut cur_line_w = 0.0_f32;
        for gsp in grp.drain(..) {
            let sp_w = measure_w(&gsp.text);
            if sp_w <= wrap_w || gsp.text.chars().count() <= 1 {
                if cur_line_w > 0.0 && cur_line_w + sp_w > wrap_w {
                    if let Some(prev) = out.last_mut() {
                        prev.is_part_of_word = false;
                    }
                    cur_line_w = 0.0;
                }
                out.push(gsp.clone());
                cur_line_w += sp_w;
                if !gsp.is_part_of_word {
                    cur_line_w = 0.0;
                }
                continue;
            }
            if cur_line_w > 0.0 {
                if let Some(prev) = out.last_mut() {
                    prev.is_part_of_word = false;
                }
                cur_line_w = 0.0;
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
                let tail_w = measure_w(&cur);
                out.push(LyricWordSpan {
                    start_secs: s0,
                    end_secs: gsp.end_secs.max(s0 + 0.01),
                    text: cur,
                    is_part_of_word: gsp.is_part_of_word,
                });
                cur_line_w = if gsp.is_part_of_word { tail_w } else { 0.0 };
            }
        }
    };
    for sp in spans {
        grp.push(sp);
        if !sp.is_part_of_word {
            flush_grp(&mut grp, &mut out);
        }
    }
    flush_grp(&mut grp, &mut out);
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
            let mut galleys = Vec::with_capacity(indices.len());
            let mut x = 0.0_f32;
            for &si in &indices {
                let g = Arc::clone(&all_galleys[si]);
                let w = g.size().x;
                xs.push(x);
                galleys.push(g);
                x += w;
            }
            VisualSpanRow {
                indices,
                galleys,
                xs,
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
    if !ml.sub_galleys.is_empty() {
        let mut sy = top_y + ml.lead_h + ml.bg_h;
        for (idx, g) in ml.sub_galleys.iter().enumerate() {
            sy += 4.0;
            let sub_a = alpha * if idx == 0 { 0.72 } else { 0.80 };
            let sub_col = spicy_ink(ink_rgb, sub_a);
            let gx = if line.opposite_aligned {
                (row_rect.right() - h_inset - g.size().x).max(row_rect.left() + h_inset)
            } else {
                row_rect.left() + h_inset
            };
            painter.galley(Pos2::new(gx, sy), Arc::clone(g), sub_col);
            sy += g.size().y;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_active_measured_line(
    painter: &Painter,
    letter_cache: &mut ActiveLetterCache,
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
        letter_cache,
        row_rect,
        h_inset,
        top_y,
        line_step_h,
        base_sz,
        line.opposite_aligned,
        false,
        line.end_secs,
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
            letter_cache,
            row_rect,
            h_inset,
            top_y + ml.lead_h + 5.0,
            bg_step_h,
            bg_sz,
            line.opposite_aligned,
            true,
            line.end_secs,
            &ml.bg_spans,
            &ml.bg_rows,
            adj_time,
            focus,
            ink_rgb,
            edge_mask,
            glow_pass,
        );
    }
    if !glow_pass && !ml.sub_galleys.is_empty() {
        let mut sy = top_y + ml.lead_h + ml.bg_h;
        for (idx, g) in ml.sub_galleys.iter().enumerate() {
            sy += 4.0;
            let base_sub = if idx == 0 { 0.68 } else { 0.80 };
            let sub_a = (base_sub * (0.45 + 0.55 * focus) * edge_mask).clamp(0.0, 1.0);
            let sub_col = spicy_ink(ink_rgb, sub_a);
            let gx = if line.opposite_aligned {
                (row_rect.right() - h_inset - g.size().x).max(row_rect.left() + h_inset)
            } else {
                row_rect.left() + h_inset
            };
            painter.galley(Pos2::new(gx, sy), Arc::clone(g), sub_col);
            sy += g.size().y;
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct RowWaveSpan {
    start_secs: f64,
    end_secs: f64,
    is_part_of_word: bool,
    visible_chars: usize,
    sx: f32,
    sw: f32,
}

#[derive(Clone, Copy, Debug)]
struct LetterLayoutSlot {
    chr: char,
    /// Positioned left x relative to word/span origin (exact shaped kerning + word-local symmetric push).
    x: f32,
    /// Logical glyph advance width at canonical `eff_sz`.
    adv_w: f32,
    /// Combined vertical lift in pixels (`<= 0.0` when lifted: RefreshedLift + RefreshedEmphasis).
    y_lift: f32,
    /// Per-character sweep progress in `[0.0, 1.0]`.
    char_p: f32,
    /// Per-character RefreshedEmphasis swell amount in `[0.0, 1.0]`.
    emphasis: f32,
    /// Smooth continuous per-glyph vertex scale in `[1.0, 1.14]`, matched to horizontal push.
    scale: f32,
}

#[derive(Clone, Debug)]
struct ComputedWordLetters {
    slots: Vec<LetterLayoutSlot>,
    /// Total word-local symmetric horizontal expansion (centered around 0; never propagates to following words).
    #[cfg(test)]
    total_extra: f32,
}

#[inline]
fn smoothstep01(u: f32) -> f32 {
    let t = u.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Spicy Lyrics Bloom Renderer (`RefreshedLift`): analytic underdamped spring response
/// (`Omega = 5.0 rad/s`, `Damping = 0.93`). Rises smoothly once with zero initial slope
/// and settles gently at `1.0` without nervous up-and-down hopping.
#[inline]
fn get_refreshed_lift(elapsed_s: f32) -> f32 {
    const OMEGA: f32 = 5.0;
    const DAMPING: f32 = 0.93;

    if !elapsed_s.is_finite() || elapsed_s <= 0.0 {
        return 0.0;
    }
    if elapsed_s >= 6.0 {
        return 1.0;
    }
    let wd = OMEGA * (1.0 - DAMPING * DAMPING).sqrt();
    let decay = (-DAMPING * OMEGA * elapsed_s).exp();
    let lift = 1.0
        - decay
            * ((wd * elapsed_s).cos() + (DAMPING * OMEGA / wd) * (wd * elapsed_s).sin());
    lift.max(0.0)
}

/// Exact CSS cubic-bezier easing curve `cubic-bezier(x1, y1, x2, y2)`.
#[inline]
fn cubic_bezier_ease(t: f32, x1: f32, y1: f32, x2: f32, y2: f32) -> f32 {
    if !t.is_finite() || t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let cx = 3.0 * x1;
    let bx = 3.0 * (x2 - x1) - cx;
    let ax = 1.0 - cx - bx;

    let cy = 3.0 * y1;
    let by = 3.0 * (y2 - y1) - cy;
    let ay = 1.0 - cy - by;

    let sample_x = |u: f32| ((ax * u + bx) * u + cx) * u;
    let sample_dx = |u: f32| (3.0 * ax * u + 2.0 * bx) * u + cx;
    let sample_y = |u: f32| ((ay * u + by) * u + cy) * u;

    // Newton-Raphson with bisection safeguard for guaranteed convergence
    let mut u = t;
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for _ in 0..8 {
        let err = sample_x(u) - t;
        if err.abs() < 1e-6 {
            break;
        }
        if err < 0.0 {
            lo = u;
        } else {
            hi = u;
        }
        let d = sample_dx(u);
        if d.abs() > 1e-5 {
            let next = u - err / d;
            if next > lo && next < hi {
                u = next;
                continue;
            }
        }
        u = 0.5 * (lo + hi);
    }
    sample_y(u)
}

/// Standard CSS `ease` = `cubic-bezier(0.25, 0.1, 0.25, 1.0)` used by Spicy Lyrics `RefreshedEmphasis`.
#[inline]
fn css_ease(t: f32) -> f32 {
    cubic_bezier_ease(t, 0.25, 0.1, 0.25, 1.0)
}

/// Smooth emphasis intensity for a word duration:
/// - Subtle micro-breath (`0.08..0.22`) on normal words (< 0.75s) for organic per-letter life
/// - Held/emphasized vocal swell (`0.22..1.00`) scaling smoothly from `0.75s` to `1.80s`
#[inline]
fn word_emphasis_strength(word_dur: f32) -> f32 {
    if word_dur >= 0.75 {
        let u = smoothstep01(((word_dur - 0.75) / 1.05).clamp(0.0, 1.0));
        0.22 + 0.78 * u
    } else {
        let u = smoothstep01(((word_dur - 0.15) / 0.60).clamp(0.0, 1.0));
        0.08 + 0.14 * u
    }
}

/// Per-letter `RefreshedEmphasis` envelope (`0.0..=1.0`) using staggered cubic-bezier attack & release:
/// `stagger = min(0.40 * phase / n, 0.40)`, `hold_s = 2.0 * phase / n`, `phase = min(word_dur, 3.0)`.
#[inline]
fn letter_emphasis_envelope(
    elapsed_word: f32,
    word_dur: f32,
    char_idx: usize,
    char_count: usize,
) -> f32 {
    let n = char_count.max(1) as f32;
    let phase = word_dur.clamp(0.08, 3.0);
    let stagger = (0.40 * phase / n).min(0.40);
    let hold_s = (2.0 * phase / n).clamp(0.09, 1.10);
    let release_dur = (word_dur * 0.32).clamp(0.22, 0.50);
    let rel_start = (word_dur - release_dur * 0.25).max(hold_s * 0.85);

    let lt = elapsed_word - (char_idx as f32) * stagger;
    if lt <= 0.0 {
        return 0.0;
    }
    let attack = css_ease((lt / hold_s).clamp(0.0, 1.0));
    let release = if lt <= rel_start {
        1.0
    } else {
        1.0 - css_ease(((lt - rel_start) / release_dur).clamp(0.0, 1.0))
    };
    (attack * release).clamp(0.0, 1.0)
}

/// Extract exact font-shaped per-character `(base_x, adv_w)` from the full word galley so kerning
/// stays intact across Latin, Cyrillic, and CJK. Falls back to non-negative prefix-width diffs if
/// the glyph count ever diverges from `text.chars()`.
fn extract_shaped_word(painter: &Painter, text: &str, font_id: &FontId) -> ShapedWord {
    let word_galley = painter.layout_no_wrap(text.to_string(), font_id.clone(), Color32::PLACEHOLDER);
    let word_h = word_galley.size().y;
    let text_chars: Vec<char> = text.chars().collect();
    let mut chars = Vec::with_capacity(text_chars.len());

    if word_galley.rows.len() == 1 && word_galley.rows[0].glyphs.len() == text_chars.len() {
        let mut prev_x = 0.0_f32;
        for (i, g) in word_galley.rows[0].glyphs.iter().enumerate() {
            let adv_w = if g.advance_width.is_finite() {
                g.advance_width.max(0.0)
            } else {
                0.0
            };
            let raw_x = if g.pos.x.is_finite() { g.pos.x } else { prev_x };
            let base_x = if i == 0 { raw_x } else { raw_x.max(prev_x) };
            chars.push(ShapedChar {
                chr: g.chr,
                base_x,
                adv_w,
            });
            prev_x = base_x;
        }
    } else {
        let mut prev_w = 0.0_f32;
        let mut prefix = String::with_capacity(text.len());
        for ch in text_chars {
            prefix.push(ch);
            let next_w = painter
                .layout_no_wrap(prefix.clone(), font_id.clone(), Color32::PLACEHOLDER)
                .size()
                .x;
            let next_w = if next_w.is_finite() {
                next_w.max(prev_w)
            } else {
                prev_w
            };
            let adv_w = (next_w - prev_w).max(0.0);
            chars.push(ShapedChar {
                chr: ch,
                base_x: prev_w,
                adv_w,
            });
            prev_w = next_w;
        }
    }

    let max_end = chars
        .iter()
        .map(|c| c.base_x + c.adv_w)
        .fold(0.0_f32, f32::max);
    let word_w = word_galley.size().x.max(max_end);

    ShapedWord {
        chars,
        word_w,
        word_h,
    }
}

/// Spicy Lyrics `RefreshedSweep` reach spillover past a span's right edge (in leading-edge space):
/// - Connected syllable (`is_part_of_word`): `0.25 * fade_w` (steady cadence across syllable seam)
/// - Held/emphasized word (`dur >= 0.75s`): `0.25..0.12 * fade_w` (lingers warmly on long note)
/// - Short word (`<= 2` visible chars): `0.50 * fade_w` (ensures short words light cleanly)
/// - Normal word: `0.25 * fade_w`
#[inline]
fn span_sweep_reach(sp: &RowWaveSpan, fade_w: f32) -> f32 {
    let dur = (sp.end_secs - sp.start_secs).max(0.025);
    if sp.is_part_of_word {
        0.25 * fade_w
    } else if dur >= 0.75 {
        let u = ((dur - 0.75) / 1.05).clamp(0.0, 1.0) as f32;
        (0.25 - 0.13 * u) * fade_w
    } else if sp.visible_chars <= 2 {
        0.50 * fade_w
    } else {
        0.25 * fade_w
    }
}

/// Compute continuous line-level `RefreshedSweep` wave centers across a visual row.
/// Returns `edge_x` (center of the `fade_w` gradient band, where `fade_l = edge_x - half_feather`
/// is 100% lit and `fade_r = edge_x + half_feather` is 0% lit).
///
/// Eliminates the first-span `sx - half_feather` velocity whip via a brief natural-cadence
/// pre-lead entry, preserves exact C0 continuity & `Reach` spillover across words/syllables,
/// isolates words across musical pauses (> 140ms), and finishes lighting the trailing fade at
/// row/run end over `RushMs = 0.50s` with cubic ease-out (`Reach = 1.00 * fade_w`).
fn compute_row_wave_edges(spans: &[RowWaveSpan], adj_time: f64, fade_w: f32) -> Vec<f32> {
    let m = spans.len();
    if m == 0 {
        return Vec::new();
    }
    const CONTIGUOUS_GAP_SECS: f64 = 0.14;
    const RUSH_SECS: f64 = 0.50;

    let half_feather = (fade_w * 0.5).max(1.0);
    let mut edges = vec![0.0_f32; m];
    let mut run_start = 0usize;

    while run_start < m {
        let mut run_end = run_start;
        while run_end + 1 < m {
            let cur = spans[run_end];
            let nxt = spans[run_end + 1];
            if cur.is_part_of_word || (nxt.start_secs - cur.end_secs) <= CONTIGUOUS_GAP_SECS {
                run_end += 1;
            } else {
                break;
            }
        }

        let sp0 = spans[run_start];
        let reach_0 = span_sweep_reach(&sp0, fade_w);
        // Entry lead matches normal reach so the first word sweeps at natural cadence instead of whipping.
        let entry_lead = reach_0.min(0.25 * fade_w);
        let gap_before = if run_start > 0 {
            (sp0.start_secs - spans[run_start - 1].end_secs).max(0.0)
        } else {
            f64::INFINITY
        };
        let dur0 = (sp0.end_secs - sp0.start_secs).max(0.05);
        let natural_speed = (sp0.sw as f64 / dur0).clamp(80.0, 360.0);
        let pre_lead = ((entry_lead as f64) / natural_speed)
            .clamp(0.035, 0.085)
            .min(gap_before * 0.45);

        let mut prev_to_head = sp0.sx + entry_lead;
        let mut run_head = if adj_time <= sp0.start_secs - pre_lead {
            sp0.sx - 0.5
        } else if adj_time < sp0.start_secs {
            let u = ((adj_time - (sp0.start_secs - pre_lead)) / pre_lead.max(1e-4))
                .clamp(0.0, 1.0) as f32;
            sp0.sx + entry_lead * smoothstep01(u)
        } else {
            prev_to_head
        };

        for k in run_start..=run_end {
            let sp = spans[k];
            let is_run_last = k == run_end;
            let from_head = prev_to_head;
            let reach_k = span_sweep_reach(&sp, fade_w);
            let to_head = (sp.sx + sp.sw + reach_k).max(from_head);
            prev_to_head = to_head;

            if adj_time >= sp.end_secs {
                let span_head = if is_run_last {
                    // Row/run end: sweep full `1.00 * fade_w` past the end over `RushMs = 0.50s` (cubic ease-out)
                    let rush_target = (sp.sx + sp.sw + fade_w + 4.0).max(to_head);
                    let rush_u = ((adj_time - sp.end_secs) / RUSH_SECS).clamp(0.0, 1.0) as f32;
                    let rush_ease = 1.0 - (1.0 - rush_u).powi(3);
                    to_head + (rush_target - to_head) * rush_ease
                } else {
                    to_head
                };
                if span_head > run_head {
                    run_head = span_head;
                }
            } else if adj_time > sp.start_secs {
                let dur = (sp.end_secs - sp.start_secs).max(0.025);
                let share = ((adj_time - sp.start_secs) / dur).clamp(0.0, 1.0) as f32;
                let span_head = from_head + (to_head - from_head) * share;
                if span_head > run_head {
                    run_head = span_head;
                }
            }
        }

        let run_edge_x = run_head - half_feather;
        for edge in &mut edges[run_start..=run_end] {
            *edge = run_edge_x;
        }
        run_start = run_end + 1;
    }

    edges
}

/// Pure word-local per-letter layout solver (Spicy Lyrics `RefreshedLift` + `RefreshedEmphasis`):
/// - One-way damped spring lift (`get_refreshed_lift`) so sung letters rise once and stay lifted.
/// - Staggered cubic-bezier emphasis swell (`css_ease`) for held words + subtle micro-breath on normal words.
/// - Strictly word-local symmetric horizontal neighbor push anchored at the center of THAT word
///   (`dx_i = cum_before + 0.5 * extra_i - 0.5 * total_extra`): left letters nudge left, right
///   letters nudge right, word center never drifts, and adjacent glyphs can NEVER overlap.
#[allow(clippy::too_many_arguments)]
fn compute_letter_layout(
    chars: &[ShapedChar],
    span_origin_x: f32,
    start_secs: f64,
    end_secs: f64,
    adj_time: f64,
    wave_x: f32,
    fade_w: f32,
    eff_sz: f32,
    focus_vis: f32,
) -> ComputedWordLetters {
    let half_feather = (fade_w * 0.5).max(1.0);
    let feather = (half_feather * 2.0).max(2.0);

    let mut visible_count = 0usize;
    let mut visible_w = 0.0_f32;
    for ch in chars {
        if !ch.chr.is_whitespace() {
            visible_count += 1;
            visible_w = visible_w.max(ch.base_x + ch.adv_w);
        }
    }
    let visible_w = visible_w.max(1.0);
    let dur_f64 = (end_secs - start_secs).max(0.025);
    let word_dur = dur_f64 as f32;
    let elapsed_word = (adj_time - start_secs) as f32;
    let emph_strength = word_emphasis_strength(word_dur);

    let mut char_ps = Vec::with_capacity(chars.len());
    let mut y_lifts = Vec::with_capacity(chars.len());
    let mut emphases = Vec::with_capacity(chars.len());
    let mut scales = Vec::with_capacity(chars.len());
    let mut extras = Vec::with_capacity(chars.len());
    let mut total_extra = 0.0_f32;
    let mut vi = 0usize;

    for ch in chars {
        let base_mid = span_origin_x + ch.base_x + ch.adv_w * 0.5;
        let char_p = ((wave_x - (base_mid - half_feather)) / feather).clamp(0.0, 1.0);
        char_ps.push(char_p);

        if ch.chr.is_whitespace() {
            y_lifts.push(0.0);
            emphases.push(0.0);
            scales.push(1.0);
            extras.push(0.0);
            continue;
        }

        let char_frac = (ch.base_x / visible_w).clamp(0.0, 0.92) as f64;
        let letter_start_s = start_secs + dur_f64 * char_frac;
        let lift = get_refreshed_lift((adj_time - letter_start_s) as f32);
        let env = letter_emphasis_envelope(elapsed_word, word_dur, vi, visible_count);
        let emphasis = (env * emph_strength).clamp(0.0, 1.0);
        vi += 1;

        let y_lift = -eff_sz * (0.0588 * lift + 0.040 * emphasis) * focus_vis;
        let scale = (1.0 + 0.11 * emphasis * focus_vis).clamp(1.0, 1.14);
        let extra = (scale - 1.0) * ch.adv_w;

        y_lifts.push(y_lift);
        emphases.push(emphasis);
        scales.push(scale);
        extras.push(extra);
        total_extra += extra;
    }

    // Cap word-local outward expansion so neighboring words on the row never touch,
    // scaling both `extra` and `(scale - 1.0)` together so swollen glyphs never collide.
    let max_total_extra = (eff_sz * 0.44).min(visible_w * 0.14);
    if total_extra > max_total_extra && total_extra > 1e-6 {
        let s = max_total_extra / total_extra;
        for (e, sc) in extras.iter_mut().zip(scales.iter_mut()) {
            *e *= s;
            *sc = (1.0 + (*sc - 1.0) * s).clamp(1.0, 1.14);
        }
        total_extra = max_total_extra;
    }

    // Exact bounding-box center anchor: `dx_first + dx_last == 0.0` at every staggered frame,
    // while `dx_{i+1} - dx_i = 0.5 * (e_i + e_{i+1}) >= 0` guarantees zero glyph overlap.
    let mut cum = 0.0_f32;
    let mut raw_dxs = Vec::with_capacity(chars.len());
    let mut first_vis_raw: Option<f32> = None;
    let mut last_vis_raw: f32 = 0.0;
    for (idx, ch) in chars.iter().enumerate() {
        let e = extras[idx];
        let raw = cum + 0.5 * e;
        cum += e;
        raw_dxs.push(raw);
        if !ch.chr.is_whitespace() {
            if first_vis_raw.is_none() {
                first_vis_raw = Some(raw);
            }
            last_vis_raw = raw;
        }
    }
    let center_shift = first_vis_raw
        .map(|f| 0.5 * (f + last_vis_raw))
        .unwrap_or(0.5 * total_extra);

    let mut slots = Vec::with_capacity(chars.len());
    for (idx, ch) in chars.iter().enumerate() {
        let dx = if ch.chr.is_whitespace() {
            0.0
        } else {
            raw_dxs[idx] - center_shift
        };
        slots.push(LetterLayoutSlot {
            chr: ch.chr,
            x: ch.base_x + dx,
            adv_w: ch.adv_w,
            y_lift: y_lifts[idx],
            char_p: char_ps[idx],
            emphasis: emphases[idx],
            scale: scales[idx],
        });
    }

    ComputedWordLetters {
        slots,
        #[cfg(test)]
        total_extra,
    }
}

/// Apply unified symmetric center-anchored horizontal push across a multi-syllable word group
/// (`is_part_of_word` chain) so adjacent syllables never collide while the word center stays fixed.
#[allow(clippy::too_many_arguments)]
fn compute_syllable_group_layouts(
    group_indices: &[usize],
    spans: &[LyricWordSpan],
    vrow_indices: &[usize],
    shaped_words: &[Arc<ShapedWord>],
    base_xs: &[f32],
    wave_edges: &[f32],
    adj_time: f64,
    fade_w: f32,
    eff_sz: f32,
    focus_vis: f32,
) -> Vec<ComputedWordLetters> {
    if group_indices.len() == 1 {
        let k = group_indices[0];
        let sp = &spans[vrow_indices[k]];
        return vec![compute_letter_layout(
            &shaped_words[k].chars,
            base_xs[k],
            sp.start_secs,
            sp.end_secs,
            adj_time,
            wave_edges[k],
            fade_w,
            eff_sz,
            focus_vis,
        )];
    }

    let half_feather = (fade_w * 0.5).max(1.0);
    let feather = (half_feather * 2.0).max(2.0);
    let group_origin_x = base_xs[group_indices[0]];

    let mut group_visible_w = 0.0_f32;
    for &k in group_indices {
        let rel_origin = base_xs[k] - group_origin_x;
        for ch in &shaped_words[k].chars {
            if !ch.chr.is_whitespace() {
                group_visible_w = group_visible_w.max(rel_origin + ch.base_x + ch.adv_w);
            }
        }
    }
    let group_visible_w = group_visible_w.max(1.0);

    let mut per_span_extras: Vec<Vec<f32>> = Vec::with_capacity(group_indices.len());
    let mut per_span_scales: Vec<Vec<f32>> = Vec::with_capacity(group_indices.len());
    let mut per_span_ps: Vec<Vec<f32>> = Vec::with_capacity(group_indices.len());
    let mut per_span_lifts: Vec<Vec<f32>> = Vec::with_capacity(group_indices.len());
    let mut per_span_emphs: Vec<Vec<f32>> = Vec::with_capacity(group_indices.len());
    let mut total_extra = 0.0_f32;

    for &k in group_indices {
        let sp = &spans[vrow_indices[k]];
        let chars = &shaped_words[k].chars;
        let mut vis_count = 0usize;
        let mut vis_w = 0.0_f32;
        for ch in chars {
            if !ch.chr.is_whitespace() {
                vis_count += 1;
                vis_w = vis_w.max(ch.base_x + ch.adv_w);
            }
        }
        let vis_w = vis_w.max(1.0);
        let dur_f64 = (sp.end_secs - sp.start_secs).max(0.025);
        let word_dur = dur_f64 as f32;
        let elapsed_word = (adj_time - sp.start_secs) as f32;
        let emph_strength = word_emphasis_strength(word_dur);

        let mut ps = Vec::with_capacity(chars.len());
        let mut lifts = Vec::with_capacity(chars.len());
        let mut emphs = Vec::with_capacity(chars.len());
        let mut scales = Vec::with_capacity(chars.len());
        let mut extras = Vec::with_capacity(chars.len());
        let mut vi = 0usize;

        for ch in chars {
            let base_mid = base_xs[k] + ch.base_x + ch.adv_w * 0.5;
            let char_p = ((wave_edges[k] - (base_mid - half_feather)) / feather).clamp(0.0, 1.0);
            ps.push(char_p);
            if ch.chr.is_whitespace() {
                lifts.push(0.0);
                emphs.push(0.0);
                scales.push(1.0);
                extras.push(0.0);
                continue;
            }
            let char_frac = (ch.base_x / vis_w).clamp(0.0, 0.92) as f64;
            let letter_start_s = sp.start_secs + dur_f64 * char_frac;
            let lift = get_refreshed_lift((adj_time - letter_start_s) as f32);
            let env = letter_emphasis_envelope(elapsed_word, word_dur, vi, vis_count);
            let emphasis = (env * emph_strength).clamp(0.0, 1.0);
            vi += 1;

            let y_lift = -eff_sz * (0.0588 * lift + 0.040 * emphasis) * focus_vis;
            let scale = (1.0 + 0.11 * emphasis * focus_vis).clamp(1.0, 1.14);
            let extra = (scale - 1.0) * ch.adv_w;
            lifts.push(y_lift);
            emphs.push(emphasis);
            scales.push(scale);
            extras.push(extra);
            total_extra += extra;
        }
        per_span_ps.push(ps);
        per_span_lifts.push(lifts);
        per_span_emphs.push(emphs);
        per_span_scales.push(scales);
        per_span_extras.push(extras);
    }

    let max_total_extra = (eff_sz * 0.44).min(group_visible_w * 0.14);
    if total_extra > max_total_extra && total_extra > 1e-6 {
        let s = max_total_extra / total_extra;
        for (extras, scales) in per_span_extras.iter_mut().zip(per_span_scales.iter_mut()) {
            for (e, sc) in extras.iter_mut().zip(scales.iter_mut()) {
                *e *= s;
                *sc = (1.0 + (*sc - 1.0) * s).clamp(1.0, 1.14);
            }
        }
        total_extra = max_total_extra;
    }

    let mut cum = 0.0_f32;
    let mut per_span_raw: Vec<Vec<f32>> = Vec::with_capacity(group_indices.len());
    let mut first_vis_raw: Option<f32> = None;
    let mut last_vis_raw: f32 = 0.0;
    for (gi, &k) in group_indices.iter().enumerate() {
        let chars = &shaped_words[k].chars;
        let mut raws = Vec::with_capacity(chars.len());
        for (idx, ch) in chars.iter().enumerate() {
            let e = per_span_extras[gi][idx];
            let raw = cum + 0.5 * e;
            cum += e;
            raws.push(raw);
            if !ch.chr.is_whitespace() {
                if first_vis_raw.is_none() {
                    first_vis_raw = Some(raw);
                }
                last_vis_raw = raw;
            }
        }
        per_span_raw.push(raws);
    }
    let center_shift = first_vis_raw
        .map(|f| 0.5 * (f + last_vis_raw))
        .unwrap_or(0.5 * total_extra);

    let mut out = Vec::with_capacity(group_indices.len());
    for (gi, &k) in group_indices.iter().enumerate() {
        let chars = &shaped_words[k].chars;
        let mut slots = Vec::with_capacity(chars.len());
        #[cfg(test)]
        let mut span_extra = 0.0_f32;
        for (idx, ch) in chars.iter().enumerate() {
            #[cfg(test)]
            {
                span_extra += per_span_extras[gi][idx];
            }
            let dx = if ch.chr.is_whitespace() {
                0.0
            } else {
                per_span_raw[gi][idx] - center_shift
            };
            slots.push(LetterLayoutSlot {
                chr: ch.chr,
                x: ch.base_x + dx,
                adv_w: ch.adv_w,
                y_lift: per_span_lifts[gi][idx],
                char_p: per_span_ps[gi][idx],
                emphasis: per_span_emphs[gi][idx],
                scale: per_span_scales[gi][idx],
            });
        }
        out.push(ComputedWordLetters {
            slots,
            #[cfg(test)]
            total_extra: span_extra,
        });
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn paint_active_rows_group(
    painter: &Painter,
    letter_cache: &mut ActiveLetterCache,
    row_rect: Rect,
    h_inset: f32,
    top_y: f32,
    line_step_h: f32,
    base_sz: f32,
    opposite_aligned: bool,
    is_bg: bool,
    line_end_s: f64,
    spans: &[LyricWordSpan],
    visual_rows: &[VisualSpanRow],
    adj_time: f64,
    focus: f32,
    ink_rgb: [u8; 3],
    edge_mask: f32,
    glow_pass: bool,
) {
    // Keep canonical `base_sz` rock-steady across focus transitions (eliminates 0.5px snapping
    // width jumps and ensures pixel-exact alignment during the blur-to-crisp crossfade).
    let eff_sz = base_sz;

    // Graceful `.Settling` tail after the line finishes singing (`~0.55s` smooth return to rest)
    const SETTLE_GRACE_SECS: f64 = 0.55;
    let group_end_s = spans.iter().map(|s| s.end_secs).fold(line_end_s, f64::max);
    let settle_env = if adj_time > group_end_s {
        let u = ((adj_time - group_end_s) / SETTLE_GRACE_SECS).clamp(0.0, 1.0) as f32;
        1.0 - smoothstep01(u)
    } else {
        1.0
    };
    let focus_vis = (focus * settle_env).clamp(0.0, 1.0);

    let lit_peak = if is_bg { 0.78 } else { 1.0 };
    let lit_rest = if is_bg { 0.18 } else { 0.24 };
    let alpha_lit = (lit_rest + (lit_peak - lit_rest) * focus) * edge_mask;
    // Active-line unsung dim alpha ~0.40 (matching Spicy Lyrics Mixed.css `--gradient-alpha-end: 0.4`)
    let dim_rest = if is_bg { 0.18 } else { 0.30 };
    let dim_peak = if is_bg { 0.28 } else { 0.40 };
    let alpha_dim = (dim_rest + (dim_peak - dim_rest) * focus) * edge_mask;

    // Spicy Lyrics Bloom Renderer fixed wide feather: `0.882 * eff_sz` (silky liquid-light edge)
    let fade_w = (eff_sz * 0.882).max(12.0);
    let half_feather = fade_w * 0.5;
    let bg_glow_scale = if is_bg { 0.62 } else { 1.0 };

    for (vr_i, vrow) in visual_rows.iter().enumerate() {
        let m = vrow.indices.len();
        if m == 0 {
            continue;
        }
        let y_center = top_y + (vr_i as f32 + 0.5) * line_step_h;

        // Fetch cached full-word shaped character layouts at canonical `eff_sz`
        let mut shaped_words: Vec<Arc<ShapedWord>> = Vec::with_capacity(m);
        let mut base_xs = Vec::with_capacity(m);
        let mut wave_inputs = Vec::with_capacity(m);
        let mut base_cursor_x = 0.0_f32;
        for k in 0..m {
            let sp = &spans[vrow.indices[k]];
            let sw = letter_cache.shaped_word(painter, &sp.text, eff_sz);
            let w = sw.word_w;
            let visible_chars = sw.chars.iter().filter(|c| !c.chr.is_whitespace()).count();
            base_xs.push(base_cursor_x);
            wave_inputs.push(RowWaveSpan {
                start_secs: sp.start_secs,
                end_secs: sp.end_secs,
                is_part_of_word: sp.is_part_of_word,
                visible_chars,
                sx: base_cursor_x,
                sw: w,
            });
            shaped_words.push(sw);
            base_cursor_x += w;
        }

        let wave_edges = compute_row_wave_edges(&wave_inputs, adj_time, fade_w);

        // Compute strictly word-local symmetric per-letter layouts (ZERO row-wide running_dx drift!)
        let mut span_layouts: Vec<ComputedWordLetters> = Vec::with_capacity(m);
        let mut k = 0usize;
        while k < m {
            let mut g_end = k;
            while g_end + 1 < m && spans[vrow.indices[g_end]].is_part_of_word {
                g_end += 1;
            }
            let group_indices: Vec<usize> = (k..=g_end).collect();
            let computed_group = compute_syllable_group_layouts(
                &group_indices,
                spans,
                &vrow.indices,
                &shaped_words,
                &base_xs,
                &wave_edges,
                adj_time,
                fade_w,
                eff_sz,
                focus_vis,
            );
            span_layouts.extend(computed_group);
            k = g_end + 1;
        }

        // Rock-steady row start (identical to static measured line; right-aligned duets never wobble)
        let row_start_x = if opposite_aligned {
            (row_rect.right() - h_inset - base_cursor_x).max(row_rect.left() + h_inset)
        } else {
            row_rect.left() + h_inset
        };

        // Paint each letter with exact kerning, one-way spring lift, word-local emphasis, and soft halo
        for k in 0..m {
            let sw = &shaped_words[k];
            let word_h = sw.word_h;
            let computed = &span_layouts[k];
            let word_base_top = y_center - word_h * 0.5;
            let wave_x = wave_edges[k];
            let span_origin_x = base_xs[k];

            for (c_idx, slot) in computed.slots.iter().enumerate() {
                if slot.chr.is_whitespace() {
                    continue;
                }
                let base_char_x = sw.chars[c_idx].base_x;
                let char_screen_x = row_start_x + span_origin_x + slot.x;
                let char_top_y = word_base_top + slot.y_lift;
                let draw_pos = Pos2::new(char_screen_x, char_top_y);
                let local_dx = slot.x - base_char_x;
                let char_wave_screen_x = row_start_x + wave_x + local_dx;

                if glow_pass {
                    if focus_vis <= 0.004 || edge_mask <= 0.004 {
                        continue;
                    }
                    let lit_smooth = smoothstep01(slot.char_p);
                    if lit_smooth <= 0.002 && slot.emphasis <= 0.002 {
                        continue;
                    }
                    // Soft continuous halo matching Spicy Lyrics (`SungLetterGlow ≈ 0.18..0.20`,
                    // `GlowAlpha = 0.50`), painted once into the 10.5px blurred FBO without double attenuation.
                    let glow_raw = (0.18 * lit_smooth + 0.50 * slot.emphasis).clamp(0.0, 0.65);
                    let glow_a =
                        (glow_raw * bg_glow_scale * focus_vis * edge_mask).clamp(0.0, 0.65);
                    if glow_a <= 0.004 {
                        continue;
                    }
                    let char_galley = letter_cache.char_galley(painter, slot.chr, eff_sz);
                    let scaled_galley =
                        scale_char_galley(&char_galley, slot.scale, slot.adv_w * 0.5);
                    painter.galley(draw_pos, scaled_galley, spicy_ink(ink_rgb, glow_a));
                } else {
                    let char_galley = letter_cache.char_galley(painter, slot.chr, eff_sz);
                    paint_swept_char(
                        painter,
                        draw_pos,
                        char_screen_x,
                        char_screen_x + slot.adv_w,
                        char_top_y,
                        char_top_y + word_h,
                        eff_sz,
                        slot.scale,
                        char_galley,
                        char_wave_screen_x,
                        half_feather,
                        ink_rgb,
                        alpha_lit,
                        alpha_dim,
                    );
                }
            }
        }
    }
}

/// Smoothly scale a single-character `Galley`'s tessellated glyph vertices around
/// `(pivot_x, baseline_y)` in local galley space. Preserves deferred texel UV normalization
/// inside `epaint`'s tessellator (zero font re-rasterization, zero atlas churn, zero 0.5px snap).
fn scale_char_galley(galley: &Arc<Galley>, scale: f32, pivot_x: f32) -> Arc<Galley> {
    let scale = scale.clamp(1.0, 1.14);
    if (scale - 1.0).abs() <= 1e-4 {
        return Arc::clone(galley);
    }
    let mut scaled = (**galley).clone();
    let mut overall_bounds = Rect::NOTHING;
    for row in &mut scaled.rows {
        if row.visuals.mesh.vertices.is_empty() {
            continue;
        }
        let baseline_y = row
            .glyphs
            .first()
            .map(|g| g.pos.y)
            .unwrap_or(row.rect.height() * 0.78);
        let pivot = Pos2::new(pivot_x, baseline_y);
        let mut row_bounds = Rect::NOTHING;
        for v in &mut row.visuals.mesh.vertices {
            v.pos = pivot + (v.pos - pivot) * scale;
            row_bounds.extend_with(v.pos);
        }
        if row_bounds.is_positive() {
            row.visuals.mesh_bounds = row_bounds;
            overall_bounds = overall_bounds.union(row_bounds);
        }
    }
    if overall_bounds.is_positive() {
        scaled.mesh_bounds = overall_bounds;
    }
    Arc::new(scaled)
}

#[allow(clippy::too_many_arguments)]
fn paint_swept_char(
    painter: &Painter,
    draw_pos: Pos2,
    char_left: f32,
    char_right: f32,
    char_top: f32,
    char_bottom: f32,
    eff_sz: f32,
    scale: f32,
    galley: Arc<Galley>,
    edge_x: f32,
    half_feather: f32,
    ink_rgb: [u8; 3],
    alpha_lit: f32,
    alpha_dim: f32,
) {
    let scale = scale.clamp(1.0, 1.14);
    let char_w = (char_right - char_left).max(0.0);
    let scaled_galley = scale_char_galley(&galley, scale, char_w * 0.5);
    let pad_x = (eff_sz * 0.16).clamp(3.0, 8.0) + 0.5 * (scale - 1.0) * char_w;
    let box_l = char_left - pad_x;
    let box_r = char_right + pad_x;
    let fade_l = edge_x - half_feather;
    let fade_r = edge_x + half_feather;

    if fade_l >= box_r {
        if alpha_lit > 0.004 {
            painter.galley(draw_pos, scaled_galley, spicy_ink(ink_rgb, alpha_lit));
        }
        return;
    }
    if fade_r <= box_l {
        if alpha_dim > 0.004 {
            painter.galley(draw_pos, scaled_galley, spicy_ink(ink_rgb, alpha_dim));
        }
        return;
    }

    let base_clip = painter.clip_rect();
    let scale_pad_y = (scale - 1.0) * eff_sz;
    let y_min = char_top - 14.0 - scale_pad_y;
    let y_max = char_bottom + 14.0 + scale_pad_y * 0.5;

    // Snap slice boundaries onto exact physical pixel columns so contiguous scissor rects never
    // overlap by 1px (bright seam) or gap by 1px (dark tear) while animating across subpixels.
    let ppp = painter.ctx().pixels_per_point().max(1.0);
    let snap = |x: f32| (x * ppp).round() / ppp;
    let px_box_l = (box_l * ppp).floor() / ppp;
    let px_box_r = (box_r * ppp).ceil() / ppp;
    let px_band_l = snap(fade_l.max(box_l)).clamp(px_box_l, px_box_r);
    let px_band_r = snap(fade_r.min(box_r)).clamp(px_band_l, px_box_r);

    if alpha_lit > 0.004 && px_band_l > px_box_l {
        let c = Rect::from_min_max(Pos2::new(px_box_l, y_min), Pos2::new(px_band_l, y_max))
            .intersect(base_clip);
        if c.width() > 0.04 {
            painter.with_clip_rect(c).galley(
                draw_pos,
                Arc::clone(&scaled_galley),
                spicy_ink(ink_rgb, alpha_lit),
            );
        }
    }

    let band_px = ((px_band_r - px_band_l) * ppp).round().max(0.0) as usize;
    if band_px > 0 {
        let slices = band_px.clamp(1, 10);
        let fade_span = (fade_r - fade_l).max(1.0);
        for s in 0..slices {
            let p0 = (s * band_px) / slices;
            let p1 = ((s + 1) * band_px) / slices;
            if p1 <= p0 {
                continue;
            }
            let x0 = px_band_l + (p0 as f32) / ppp;
            let x1 = px_band_l + (p1 as f32) / ppp;
            let xm = 0.5 * (x0 + x1);
            let u = ((xm - fade_l) / fade_span).clamp(0.0, 1.0);
            let a = alpha_lit + (alpha_dim - alpha_lit) * smoothstep01(u);
            if a <= 0.004 {
                continue;
            }
            let sc = Rect::from_min_max(Pos2::new(x0, y_min), Pos2::new(x1, y_max))
                .intersect(base_clip);
            if sc.width() > 0.02 {
                painter.with_clip_rect(sc).galley(
                    draw_pos,
                    Arc::clone(&scaled_galley),
                    spicy_ink(ink_rgb, a),
                );
            }
        }
    }

    if alpha_dim > 0.004 && px_box_r > px_band_r {
        let c = Rect::from_min_max(Pos2::new(px_band_r, y_min), Pos2::new(px_box_r, y_max))
            .intersect(base_clip);
        if c.width() > 0.04 {
            painter
                .with_clip_rect(c)
                .galley(draw_pos, scaled_galley, spicy_ink(ink_rgb, alpha_dim));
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
            romanized: None,
            translated: None,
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
                    romanized: None,
                    translated: None,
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
                    romanized: None,
                    translated: None,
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
                            false,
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

    #[test]
    fn per_letter_zero_overlap_across_latin_cyrillic_cjk() {
        let ctx = egui::Context::default();
        crate::ui::apply_font_choice(&ctx, crate::i18n::FontChoice::SoftSans);
        let eff_sz = 38.0_f32;
        let fade_w = (eff_sz * 0.882).max(12.0);
        let half_feather = fade_w * 0.5;
        let words = ["waves", "помоги", "夜に駆ける"];

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let mut cache = ActiveLetterCache::default();

            for word in words {
                let shaped = cache.shaped_word(&painter, word, eff_sz);
                assert_eq!(
                    shaped.chars.len(),
                    word.chars().count(),
                    "every character in {word:?} must produce a shaped slot"
                );

                // Verify single-char galleys share identical row height for pixel-exact baseline alignment
                for ch in &shaped.chars {
                    let g = cache.char_galley(&painter, ch.chr, eff_sz);
                    assert!(
                        (g.size().y - shaped.word_h).abs() < 0.5,
                        "char {:?} height {} drifted from word height {} in {word:?}",
                        ch.chr,
                        g.size().y,
                        shaped.word_h
                    );
                }

                // Sweep across a held word (full RefreshedEmphasis + RefreshedLift) at 25 steps and prove zero overlap
                let start_s = 1.0_f64;
                let end_s = 2.8_f64;
                let start_x = -half_feather - 4.0;
                let end_x = shaped.word_w + half_feather + 4.0;
                for step in 0..=24 {
                    let frac = step as f32 / 24.0;
                    let wave_x = start_x + (end_x - start_x) * frac;
                    let adj_time = start_s + (end_s - start_s) * (frac as f64);
                    let computed = compute_letter_layout(
                        &shaped.chars,
                        0.0,
                        start_s,
                        end_s,
                        adj_time,
                        wave_x,
                        fade_w,
                        eff_sz,
                        1.0,
                    );
                    assert_eq!(computed.slots.len(), shaped.chars.len());
                    assert!(computed.total_extra >= 0.0);

                    for i in 0..computed.slots.len().saturating_sub(1) {
                        let cur = computed.slots[i];
                        let nxt = computed.slots[i + 1];
                        let native_dx = shaped.chars[i + 1].base_x - shaped.chars[i].base_x;
                        let dyn_dx = nxt.x - cur.x;
                        assert!(
                            dyn_dx >= native_dx - 1e-4,
                            "spacing shrank between {:?} and {:?} in {word:?} at step {step}: dyn={dyn_dx}, native={native_dx}",
                            cur.chr,
                            nxt.chr
                        );
                        let native_kern_tol = (shaped.chars[i].base_x + shaped.chars[i].adv_w
                            - shaped.chars[i + 1].base_x)
                            .max(0.0);
                        let cur_scaled_right = cur.x + 0.5 * cur.adv_w * (1.0 + cur.scale);
                        let nxt_scaled_left = nxt.x + 0.5 * nxt.adv_w * (1.0 - nxt.scale);
                        assert!(
                            cur_scaled_right <= nxt_scaled_left + native_kern_tol + 0.05,
                            "scaled glyph overlap detected between {:?} (scale={:.3}) and {:?} (scale={:.3}) in {word:?} at step {step}: right={cur_scaled_right}, next_left={nxt_scaled_left}, kern_tol={native_kern_tol}",
                            cur.chr,
                            cur.scale,
                            nxt.chr,
                            nxt.scale
                        );
                    }
                }
            }
        });
    }

    #[test]
    fn per_letter_emphasis_scale_peaks_and_returns_to_rest() {
        let ctx = egui::Context::default();
        crate::ui::apply_font_choice(&ctx, crate::i18n::FontChoice::SoftSans);
        let eff_sz = 38.0_f32;
        let fade_w = (eff_sz * 0.882).max(12.0);
        let half_feather = fade_w * 0.5;

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let mut cache = ActiveLetterCache::default();
            let shaped = cache.shaped_word(&painter, "waves", eff_sz);

            // Before word onset: every glyph sits cleanly at scale == 1.0
            let before = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.8,
                0.5,
                -half_feather - 4.0,
                fade_w,
                eff_sz,
                1.0,
            );
            for slot in &before.slots {
                assert_eq!(slot.scale, 1.0, "scale before onset must be 1.0");
            }

            // Sustained emphasized note: smooth scale peaks > 1.05 and stays <= 1.14
            let mut peak_scale = 1.0_f32;
            for step in 0..=36 {
                let t = 1.0 + (step as f64) * 0.05;
                let computed = compute_letter_layout(
                    &shaped.chars,
                    0.0,
                    1.0,
                    2.8,
                    t,
                    shaped.word_w + half_feather,
                    fade_w,
                    eff_sz,
                    1.0,
                );
                for slot in &computed.slots {
                    assert!(
                        (1.0..=1.14).contains(&slot.scale),
                        "scale must stay clamped in 1.0..=1.14, got {}",
                        slot.scale
                    );
                    peak_scale = peak_scale.max(slot.scale);
                }
            }
            assert!(
                peak_scale > 1.05,
                "sustained emphasized note must swell scale > 1.05, got {peak_scale}"
            );

            // After release finishes: every glyph returns cleanly to 1.0
            let after = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.8,
                4.2,
                shaped.word_w + half_feather + 4.0,
                fade_w,
                eff_sz,
                1.0,
            );
            for slot in &after.slots {
                assert_eq!(slot.scale, 1.0, "scale after release must return to 1.0");
            }

            // At rest (focus_vis == 0.0), even mid-word, scale stays 1.0
            let at_rest = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.8,
                1.9,
                shaped.word_w * 0.5,
                fade_w,
                eff_sz,
                0.0,
            );
            for slot in &at_rest.slots {
                assert_eq!(slot.scale, 1.0, "scale at rest (focus_vis=0) must be 1.0");
            }

            // Verify scale_char_galley fast-paths 1.0 and scales mesh vertices smoothly around pivot
            let ch = shaped.chars[0];
            let base_g = cache.char_galley(&painter, ch.chr, eff_sz);
            let same_g = scale_char_galley(&base_g, 1.0, ch.adv_w * 0.5);
            assert!(Arc::ptr_eq(&base_g, &same_g), "scale=1.0 should reuse cached galley");

            let target_scale = 1.11_f32;
            let scaled_g = scale_char_galley(&base_g, target_scale, ch.adv_w * 0.5);
            let base_bb = base_g.rows[0].visuals.mesh_bounds;
            let scaled_bb = scaled_g.rows[0].visuals.mesh_bounds;
            assert!(
                (scaled_bb.width() - base_bb.width() * target_scale).abs() < 0.05,
                "scaled mesh width {} should equal {} * {}",
                scaled_bb.width(),
                base_bb.width(),
                target_scale
            );
            assert!(
                (scaled_bb.height() - base_bb.height() * target_scale).abs() < 0.05,
                "scaled mesh height {} should equal {} * {}",
                scaled_bb.height(),
                base_bb.height(),
                target_scale
            );
        });
    }

    #[test]
    fn per_letter_wave_progression_and_one_way_lift() {
        let ctx = egui::Context::default();
        crate::ui::apply_font_choice(&ctx, crate::i18n::FontChoice::SoftSans);
        let eff_sz = 38.0_f32;
        let fade_w = (eff_sz * 0.882).max(12.0);
        let half_feather = fade_w * 0.5;

        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            let font_id = spicy_bold_font(eff_sz);
            let shaped = extract_shaped_word(&painter, "waves", &font_id);

            // Before word starts: all letters dim and flat on baseline
            let before = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.5,
                0.5,
                -half_feather - 2.0,
                fade_w,
                eff_sz,
                1.0,
            );
            assert_eq!(before.total_extra, 0.0);
            for slot in &before.slots {
                assert_eq!(slot.char_p, 0.0);
                assert_eq!(slot.y_lift, 0.0);
                assert_eq!(slot.emphasis, 0.0);
            }

            // Mid-word wave centered right over 'v' (index 2)
            let v_mid = shaped.chars[2].base_x + shaped.chars[2].adv_w * 0.5;
            let mid = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.5,
                1.75,
                v_mid,
                fade_w,
                eff_sz,
                1.0,
            );
            for i in 0..mid.slots.len() - 1 {
                assert!(
                    mid.slots[i].char_p >= mid.slots[i + 1].char_p,
                    "per-letter progress must be monotonic left-to-right: {:?}",
                    mid.slots
                );
            }
            assert!(mid.slots[0].char_p > 0.90, "'w' should already be bright");
            assert!(mid.slots[4].char_p < 0.35, "'s' should still be emerging");
            assert!(
                mid.slots[0].y_lift < -1.5,
                "sung letter 'w' should stay gently lifted via RefreshedLift, got {}",
                mid.slots[0].y_lift
            );
            assert!(mid.slots[0].emphasis > 0.3, "held word should build RefreshedEmphasis");
            assert!(mid.total_extra > 0.0, "held word should apply symmetric local push");

            // After word finishes (while line is still active, focus_vis = 1.0):
            // Letters STAY gently lifted (one-way RefreshedLift, no typewriter drop-back!),
            // while word-local emphasis & horizontal push release cleanly back to 0.
            let after_sung = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.5,
                4.0,
                shaped.word_w + half_feather + 4.0,
                fade_w,
                eff_sz,
                1.0,
            );
            assert_eq!(after_sung.total_extra, 0.0);
            let expected_lift = -eff_sz * 0.0588;
            for slot in &after_sung.slots {
                assert_eq!(slot.char_p, 1.0);
                assert_eq!(slot.emphasis, 0.0);
                assert!(
                    (slot.y_lift - expected_lift).abs() < 0.15,
                    "sung letter should stay gently lifted near {expected_lift}, got {}",
                    slot.y_lift
                );
            }

            // When line settles (focus_vis -> 0.0): lift relaxes cleanly back to baseline 0.0
            let settled = compute_letter_layout(
                &shaped.chars,
                0.0,
                1.0,
                2.5,
                4.0,
                shaped.word_w + half_feather + 4.0,
                fade_w,
                eff_sz,
                0.0,
            );
            for slot in &settled.slots {
                assert_eq!(slot.y_lift, 0.0);
            }
        });
    }

    #[test]
    fn refreshed_lift_monotonic_and_settles_without_nan() {
        assert_eq!(get_refreshed_lift(-1.0), 0.0);
        assert_eq!(get_refreshed_lift(0.0), 0.0);
        assert_eq!(get_refreshed_lift(f32::NAN), 0.0);
        assert_eq!(get_refreshed_lift(f32::NEG_INFINITY), 0.0);
        assert_eq!(get_refreshed_lift(f32::INFINITY), 0.0);

        // Smooth C1 onset (near-zero initial slope) and monotonic rise up to spring settling peak
        let mut prev = 0.0_f32;
        for step in 1..=160 {
            let t = step as f32 * 0.01; // 0.01s .. 1.60s (before wd*t = pi at 1.71s)
            let v = get_refreshed_lift(t);
            assert!(v.is_finite(), "lift must never be NaN/Inf at t={t}");
            assert!(
                v >= prev - 1e-6,
                "RefreshedLift must rise monotonically through t={t}: prev={prev}, cur={v}"
            );
            prev = v;
        }
        // Check gentle initial slope (no abrupt infinite-slope kick)
        assert!(
            get_refreshed_lift(0.01) < 0.01,
            "initial slope at t=0.01s should be gentle, got {}",
            get_refreshed_lift(0.01)
        );
        // Settles cleanly to 1.0 with negligible underdamped overshoot (< 0.1%)
        for t in [1.71_f32, 2.5, 4.0, 6.0, 12.0, 100.0] {
            let v = get_refreshed_lift(t);
            assert!(v.is_finite());
            assert!(
                (v - 1.0).abs() < 0.002,
                "RefreshedLift should settle cleanly to 1.0 at t={t}, got {v}"
            );
        }
    }

    #[test]
    fn cubic_bezier_ease_endpoints_and_smoothness() {
        assert_eq!(css_ease(-0.5), 0.0);
        assert_eq!(css_ease(0.0), 0.0);
        assert_eq!(css_ease(1.0), 1.0);
        assert_eq!(css_ease(1.5), 1.0);
        assert_eq!(css_ease(f32::NAN), 0.0);

        // Strictly monotonic & smooth across 100 steps, with classic CSS ease shape (fast rise, soft landing)
        let mut prev = 0.0_f32;
        for step in 1..=100 {
            let t = step as f32 / 100.0;
            let y = css_ease(t);
            assert!(y.is_finite());
            assert!(
                y >= prev && y <= 1.0 + 1e-5,
                "css_ease must be monotonic in [0,1] at t={t}: prev={prev}, y={y}"
            );
            prev = y;
        }
        // CSS ease(0.5) ≈ 0.802 (faster early rise, gentler ease-out than linear)
        let mid = css_ease(0.5);
        assert!(
            (0.75..=0.85).contains(&mid),
            "css_ease(0.5) should match CSS ease (~0.802), got {mid}"
        );
        // Linear curve cubic_bezier(0,0,1,1) matches identity
        for step in 0..=10 {
            let t = step as f32 / 10.0;
            assert!((cubic_bezier_ease(t, 0.0, 0.0, 1.0, 1.0) - t).abs() < 1e-4);
        }
    }

    #[test]
    fn word_local_symmetric_push_stays_centered_with_zero_downstream_drift() {
        // Synthetic uniform word of 5 characters (each 20px wide, total width 100px, center at 50px)
        let chars: Vec<ShapedChar> = ['s', 'p', 'i', 'c', 'y']
            .iter()
            .enumerate()
            .map(|(i, &chr)| ShapedChar {
                chr,
                base_x: i as f32 * 20.0,
                adv_w: 20.0,
            })
            .collect();
        let eff_sz = 38.0_f32;
        let fade_w = eff_sz * 0.882;

        // Mid-stagger (t = 2.0s into [1.0, 3.0]): bounding box center stays anchored even while
        // left letters have swelled ahead of right letters.
        let staggered = compute_letter_layout(
            &chars,
            0.0,
            1.0,
            3.0,
            2.0,
            120.0,
            fade_w,
            eff_sz,
            1.0,
        );
        assert!(staggered.total_extra > 0.5, "held word should expand locally");
        let orig_center = 0.5 * (chars[0].base_x + chars[4].base_x + chars[4].adv_w);
        let stag_center =
            0.5 * (staggered.slots[0].x + staggered.slots[4].x + staggered.slots[4].adv_w);
        assert!(
            (stag_center - orig_center).abs() < 1e-3,
            "staggered word center must stay anchored: orig={orig_center}, new={stag_center}"
        );

        // Full sustain (t = 2.5s into [1.0, 3.0]) once all letters have reached peak swell
        let computed = compute_letter_layout(
            &chars,
            0.0,
            1.0,
            3.0,
            2.5,
            120.0,
            fade_w,
            eff_sz,
            1.0,
        );
        assert!(computed.total_extra > 0.5, "held word should expand locally");

        // Leftmost letter nudges left (< 0), rightmost letter nudges right (> base_x) symmetrically
        let left_dx = computed.slots[0].x - chars[0].base_x;
        let right_dx = computed.slots[4].x - chars[4].base_x;
        assert!(left_dx < 0.0, "left edge should nudge left, got {left_dx}");
        assert!(right_dx > 0.0, "right edge should nudge right, got {right_dx}");
        assert!(
            (left_dx + right_dx).abs() < 1e-3,
            "outermost letter displacements must be symmetric: left={left_dx}, right={right_dx}"
        );

        // Exact center of the expanded word stays anchored at 50.0px!
        let new_left_edge = computed.slots[0].x;
        let new_right_edge = computed.slots[4].x + computed.slots[4].adv_w;
        let new_center = 0.5 * (new_left_edge + new_right_edge);
        assert!(
            (new_center - orig_center).abs() < 1e-3,
            "word center must stay anchored: orig={orig_center}, new={new_center}"
        );

        // Sum of signed displacements across symmetric uniform swell is 0
        let dx_sum: f32 = computed
            .slots
            .iter()
            .zip(chars.iter())
            .map(|(s, c)| s.x - c.base_x)
            .sum();
        assert!(
            dx_sum.abs() < 1e-3,
            "symmetric push displacements must sum to 0, got sum={dx_sum}"
        );

        // Subsequent word placed at static base_x = 120.0 is 100% unaffected (zero row_running_dx!)
        let next_word_origin = 120.0_f32;
        let next_computed = compute_letter_layout(
            &chars,
            next_word_origin,
            3.1,
            3.5,
            2.0,
            120.0,
            fade_w,
            eff_sz,
            1.0,
        );
        for (slot, ch) in next_computed.slots.iter().zip(chars.iter()) {
            assert_eq!(
                slot.x, ch.base_x,
                "upcoming word must have zero horizontal drift while previous word swells"
            );
        }
    }

    #[test]
    fn continuous_sweep_monotonic_no_first_word_whip_with_spillover_and_rush() {
        let fade_w = 34.0_f32;
        let half_feather = fade_w * 0.5;
        // Multi-word row starting with a short opening word ("I ") followed by normal words
        let spans = [
            RowWaveSpan {
                start_secs: 1.0,
                end_secs: 1.20,
                is_part_of_word: false,
                visible_chars: 1, // short word ("I") -> Reach = 0.50 * fade_w
                sx: 0.0,
                sw: 14.0,
            },
            RowWaveSpan {
                start_secs: 1.20,
                end_secs: 1.70,
                is_part_of_word: false,
                visible_chars: 4, // normal word ("love") -> Reach = 0.25 * fade_w
                sx: 14.0,
                sw: 70.0,
            },
            RowWaveSpan {
                start_secs: 1.70,
                end_secs: 2.30,
                is_part_of_word: false,
                visible_chars: 5, // row-end word ("music") -> RushMs = 0.50s to 1.00 * fade_w
                sx: 84.0,
                sw: 90.0,
            },
        ];

        // 1. Strict monotonicity across the entire timeline (before pre-lead -> after rush)
        let mut prev_edge = f32::NEG_INFINITY;
        for step in 0..=260 {
            let t = 0.70 + (step as f64) * 0.01; // 0.70s .. 3.30s
            let edges = compute_row_wave_edges(&spans, t, fade_w);
            assert_eq!(edges[0], edges[1]);
            assert_eq!(edges[1], edges[2]);
            assert!(
                edges[0] >= prev_edge - 1e-4,
                "continuous row wave must be monotonic at t={t:.2}: prev={prev_edge}, cur={}",
                edges[0]
            );
            prev_edge = edges[0];
        }

        // 2. No first-word velocity whip: opening word ("I") speed is smooth & comparable to word 2
        let e_start = compute_row_wave_edges(&spans, 1.00, fade_w)[0];
        let e_w1_end = compute_row_wave_edges(&spans, 1.20, fade_w)[0];
        let e_w2_end = compute_row_wave_edges(&spans, 1.70, fade_w)[0];
        let v1 = (e_w1_end - e_start) / 0.20;
        let v2 = (e_w2_end - e_w1_end) / 0.50;
        assert!(
            v1 < v2 * 1.5,
            "short opening word must not whip faster than normal cadence: v1={v1:.1} px/s, v2={v2:.1} px/s"
        );

        // 3. Smooth Reach spillover: at end of short word 1, leading edge spills ~0.50 * fade_w into word 2
        let head_w1_end = e_w1_end + half_feather;
        assert!(
            (head_w1_end - (14.0 + 0.50 * fade_w)).abs() < 0.2,
            "short word reach spillover should be 0.50*fade_w, got head={head_w1_end}"
        );
        // At end of normal word 2, leading edge spills ~0.25 * fade_w into word 3
        let head_w2_end = e_w2_end + half_feather;
        assert!(
            (head_w2_end - (84.0 + 0.25 * fade_w)).abs() < 0.2,
            "normal word reach spillover should be 0.25*fade_w, got head={head_w2_end}"
        );

        // 4. RushMs = 0.50s cubic ease-out finishes lighting trailing fade smoothly after row end
        let e_row_end = compute_row_wave_edges(&spans, 2.30, fade_w)[2];
        let e_rush_mid = compute_row_wave_edges(&spans, 2.55, fade_w)[2];
        let e_rush_done = compute_row_wave_edges(&spans, 2.80, fade_w)[2];
        assert!(
            e_rush_mid > e_row_end + 10.0 && e_rush_mid < e_rush_done,
            "RushMs cubic ease-out should progress smoothly through mid-rush: end={e_row_end}, mid={e_rush_mid}, done={e_rush_done}"
        );
        // After 0.50s rush, full trailing fade has swept past row end (`fade_l >= row_w`)
        let fade_l_done = e_rush_done - half_feather;
        assert!(
            fade_l_done >= 84.0 + 90.0,
            "row end must be 100% lit after RushMs=0.50s, got fade_l={fade_l_done}"
        );
    }

    #[test]
    fn row_wave_continuity_across_syllables_and_pause_isolation() {
        let spans = [
            RowWaveSpan {
                start_secs: 1.0,
                end_secs: 1.5,
                is_part_of_word: true,
                visible_chars: 2,
                sx: 0.0,
                sw: 46.0,
            },
            RowWaveSpan {
                start_secs: 1.5,
                end_secs: 2.0,
                is_part_of_word: false,
                visible_chars: 3,
                sx: 46.0,
                sw: 59.0,
            },
            RowWaveSpan {
                start_secs: 2.6,
                end_secs: 3.2,
                is_part_of_word: false,
                visible_chars: 5,
                sx: 115.0,
                sw: 95.0,
            },
        ];
        let fade_w = 34.0_f32;
        let half_feather = fade_w * 0.5;

        // Before line starts: every span rests behind its own leading edge
        let e0 = compute_row_wave_edges(&spans, 0.8, fade_w);
        assert!(e0[0] < spans[0].sx - half_feather);
        assert!(e0[2] < spans[2].sx - half_feather);

        // Seamless syllable handoff across t = 1.5 ("wa" -> "ves")
        let e_pre = compute_row_wave_edges(&spans, 1.499, fade_w);
        let e_at = compute_row_wave_edges(&spans, 1.500, fade_w);
        let e_post = compute_row_wave_edges(&spans, 1.501, fade_w);
        assert_eq!(e_at[0], e_at[1], "connected syllables must share one continuous wave");
        assert!((e_at[0] - e_pre[0]).abs() < 0.5, "handoff must not jump before seam");
        assert!((e_post[1] - e_at[1]).abs() < 0.5, "handoff must not jump after seam");
        assert!(e_post[1] > e_pre[0], "wave must advance monotonically across seam");

        // During pause (t = 2.35): first word almost/fully finished rushing, post-pause word still isolated
        let e_pause = compute_row_wave_edges(&spans, 2.35, fade_w);
        assert!(
            e_pause[1] >= spans[1].sx + spans[1].sw + half_feather,
            "first word should finish settling during pause"
        );
        assert!(
            e_pause[2] < spans[2].sx - half_feather,
            "upcoming word after a musical pause must not ignite prematurely"
        );

        // Post-pause word ignites smoothly and settles after RushMs = 0.50s
        let e_mid = compute_row_wave_edges(&spans, 2.9, fade_w);
        assert!(e_mid[2] > spans[2].sx && e_mid[2] < spans[2].sx + spans[2].sw);
        let e_done = compute_row_wave_edges(&spans, 3.75, fade_w);
        assert!(e_done[2] >= spans[2].sx + spans[2].sw + half_feather);
    }
}
