pub mod diffuse;
pub mod icons;
pub mod spicy_karaoke;
pub mod visualizer;

use crate::audio::engine::UiSoundKind;
use crate::i18n::FontChoice;
use crate::ui::diffuse::paint_gaussian_bloom;
use crate::ui::icons::{paint_icon, Icon};
use egui::{
    Align2, Color32, Context, CornerRadius, CursorIcon, FontData, FontDefinitions, FontFamily,
    FontId, Painter, PointerButton, Pos2, Rect, ResizeDirection, Response, Sense, Stroke, Style,
    TextureId, Ui, Vec2, ViewportCommand, Visuals,
};
use std::fs;
use std::sync::Arc;

const NDOT_FONT_BYTES: &[u8] = include_bytes!("../../assets/ndot_nothing.ttf");

pub const BG_SHELL: Color32 = Color32::from_rgb(9, 9, 11);
pub const BG_ELEVATED: Color32 = Color32::from_rgba_premultiplied(20, 20, 24, 215);
pub const BG_HOVER_SOFT: Color32 = Color32::from_rgb(28, 28, 33);
pub const BG_ACTIVE_SOFT: Color32 = Color32::from_rgb(38, 38, 44);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(16, 16, 16, 16);
pub const BORDER_SOFT: Color32 = Color32::from_rgba_premultiplied(34, 34, 34, 34);

pub const PURE_WHITE: Color32 = Color32::from_rgb(255, 255, 255);
pub const PEARL_WHITE: Color32 = Color32::from_rgb(236, 236, 240);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(230, 230, 235);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 154, 162);
pub const TEXT_DIM: Color32 = Color32::from_rgb(96, 96, 104);

#[derive(Clone, Copy)]
pub struct BloomCtx {
    pub tex: Option<TextureId>,
    pub strength: f32,
}

impl BloomCtx {
    pub fn off() -> Self {
        Self {
            tex: None,
            strength: 0.0,
        }
    }

    pub fn is_on(self) -> bool {
        self.tex.is_some() && self.strength > 0.01
    }
}

pub fn configure_soft_monochrome_theme(ctx: &Context, font_choice: FontChoice) {
    apply_font_choice(ctx, font_choice);

    let mut style = Style::default();
    style.interaction.selectable_labels = false;
    style.animation_time = 0.20;

    let mut visuals = Visuals::dark();
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = Color32::from_rgb(16, 16, 20);
    visuals.extreme_bg_color = Color32::from_rgb(8, 8, 10);
    visuals.faint_bg_color = Color32::from_rgb(16, 16, 20);
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.window_corner_radius = CornerRadius::same(16);
    visuals.menu_corner_radius = CornerRadius::same(12);

    visuals.selection.bg_fill = Color32::from_rgb(48, 48, 56);
    visuals.selection.stroke = Stroke::new(1.0_f32, PEARL_WHITE);

    visuals.widgets.noninteractive.bg_fill = BG_SHELL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);

    visuals.widgets.inactive.bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);

    visuals.widgets.hovered.bg_fill = BG_HOVER_SOFT;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER_SOFT;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_SOFT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, PEARL_WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);

    visuals.widgets.active.bg_fill = BG_ACTIVE_SOFT;
    visuals.widgets.active.weak_bg_fill = BG_ACTIVE_SOFT;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, PEARL_WHITE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, PURE_WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(6.0, 5.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    ctx.set_style(style);
}

pub fn spicy_bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("spicy_bold".into()))
}

pub fn apply_font_choice(ctx: &Context, choice: FontChoice) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "ndot_nothing".to_owned(),
        Arc::new(FontData::from_static(NDOT_FONT_BYTES)),
    );

    let try_load_first = |paths: &[&str]| -> Option<Vec<u8>> {
        for p in paths {
            if let Ok(b) = fs::read(p) {
                return Some(b);
            }
        }
        None
    };

    // Universal crisp Cyrillic + Latin + Unicode symbol fallbacks so NO font ever shows missing glyph boxes!
    if let Some(base_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    ]) {
        fonts.font_data.insert(
            "fallback_segoe".to_owned(),
            Arc::new(FontData::from_owned(base_bytes)),
        );
    }
    if let Some(sym_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\seguisym.ttf",
        "/System/Library/Fonts/Apple Symbols.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]) {
        fonts.font_data.insert(
            "fallback_symbols".to_owned(),
            Arc::new(FontData::from_owned(sym_bytes)),
        );
    }

    let primary_bytes_opt: Option<Vec<u8>> = match choice {
        FontChoice::SoftSans => try_load_first(&[
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]),
        FontChoice::LightSans => try_load_first(&[
            r"C:\Windows\Fonts\segoeuil.ttf",
            r"C:\Windows\Fonts\segoeuisl.ttf",
            r"C:\Windows\Fonts\calibril.ttf",
            "/System/Library/Fonts/SFNS.ttf",
            "/usr/share/fonts/truetype/noto/NotoSans-Light.ttf",
        ]),
        FontChoice::NothingDot => None,
        FontChoice::ModernGeometric => try_load_first(&[
            r"C:\Windows\Fonts\bahnschrift.ttf",
            r"C:\Windows\Fonts\trebuc.ttf",
            "/System/Library/Fonts/Supplemental/Futura.ttc",
            "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        ]),
        FontChoice::HumanistSans => try_load_first(&[
            r"C:\Windows\Fonts\calibri.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
            "/System/Library/Fonts/Supplemental/GillSans.ttc",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ]),
        FontChoice::CleanVerdana => try_load_first(&[
            r"C:\Windows\Fonts\verdana.ttf",
            r"C:\Windows\Fonts\tahoma.ttf",
            "/System/Library/Fonts/Supplemental/Verdana.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]),
        FontChoice::ClassicTrebuchet => try_load_first(&[
            r"C:\Windows\Fonts\trebuc.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
            "/System/Library/Fonts/Supplemental/Trebuchet MS.ttf",
        ]),
        FontChoice::ElegantCandara => try_load_first(&[
            r"C:\Windows\Fonts\Candara.ttf",
            r"C:\Windows\Fonts\corbel.ttf",
            r"C:\Windows\Fonts\segoeui.ttf",
            "/System/Library/Fonts/Optima.ttc",
        ]),
        FontChoice::EditorialSerif => try_load_first(&[
            r"C:\Windows\Fonts\georgia.ttf",
            r"C:\Windows\Fonts\pala.ttf",
            r"C:\Windows\Fonts\times.ttf",
            "/System/Library/Fonts/Supplemental/Georgia.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        ]),
        FontChoice::TechnicalMono => try_load_first(&[
            r"C:\Windows\Fonts\CascadiaCode.ttf",
            r"C:\Windows\Fonts\CascadiaMono.ttf",
            r"C:\Windows\Fonts\consola.ttf",
            "/System/Library/Fonts/Menlo.ttc",
            "/System/Library/Fonts/SFNSMono.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        ]),
    };

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.clear();
        if choice == FontChoice::NothingDot {
            prop.push("ndot_nothing".to_owned());
        } else if let Some(bytes) = primary_bytes_opt {
            fonts.font_data.insert(
                "selected_primary".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            prop.push("selected_primary".to_owned());
        }
        if fonts.font_data.contains_key("fallback_segoe") {
            prop.push("fallback_segoe".to_owned());
        }
        if fonts.font_data.contains_key("fallback_symbols") {
            prop.push("fallback_symbols".to_owned());
        }
        // Keep egui's built-in Ubuntu/NotoEmoji at the tail for rare math/emoji symbols
        prop.push("Ubuntu-Light".to_owned());
        prop.push("NotoEmoji-Regular".to_owned());
    }

    let mut spicy_bold_chain: Vec<String> = Vec::new();
    if let Some(bold_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\segoeuib.ttf",
        r"C:\Windows\Fonts\arialbd.ttf",
        "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    ]) {
        fonts.font_data.insert(
            "spicy_bold_primary".to_owned(),
            Arc::new(FontData::from_owned(bold_bytes)),
        );
        spicy_bold_chain.push("spicy_bold_primary".to_owned());
    }
    if choice != FontChoice::NothingDot && fonts.font_data.contains_key("selected_primary") {
        spicy_bold_chain.push("selected_primary".to_owned());
    }
    if fonts.font_data.contains_key("fallback_segoe") {
        spicy_bold_chain.push("fallback_segoe".to_owned());
    }
    if fonts.font_data.contains_key("fallback_symbols") {
        spicy_bold_chain.push("fallback_symbols".to_owned());
    }
    spicy_bold_chain.push("Ubuntu-Light".to_owned());
    spicy_bold_chain.push("NotoEmoji-Regular".to_owned());
    fonts
        .families
        .insert(FontFamily::Name("spicy_bold".into()), spicy_bold_chain);

    if let Some(mono_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\CascadiaCode.ttf",
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        "/System/Library/Fonts/Menlo.ttc",
        "/System/Library/Fonts/SFNSMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
    ]) {
        fonts.font_data.insert(
            "soft_mono".to_owned(),
            Arc::new(FontData::from_owned(mono_bytes)),
        );
        if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
            mono.insert(0, "soft_mono".to_owned());
            if fonts.font_data.contains_key("fallback_segoe") {
                mono.push("fallback_segoe".to_owned());
            }
            if fonts.font_data.contains_key("fallback_symbols") {
                mono.push("fallback_symbols".to_owned());
            }
        }
    }

    ctx.set_fonts(fonts);
}

#[derive(Debug, Clone, Copy)]
pub struct Spring1D {
    pub pos: f32,
    pub vel: f32,
    pub target: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring1D {
    pub fn new(initial: f32, stiffness: f32, damping: f32) -> Self {
        Self {
            pos: initial,
            vel: 0.0,
            target: initial,
            stiffness,
            damping,
        }
    }

    pub fn step(&mut self, dt: f32) -> bool {
        let dt = dt.clamp(0.001, 0.033);
        let half = dt * 0.5;
        for _ in 0..2 {
            let force = (self.target - self.pos) * self.stiffness - self.vel * self.damping;
            self.vel += force * half;
            self.pos += self.vel * half;
        }
        if (self.target - self.pos).abs() < 0.001 && self.vel.abs() < 0.01 {
            self.pos = self.target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }

    pub fn is_moving(&self) -> bool {
        (self.target - self.pos).abs() >= 0.001 || self.vel.abs() >= 0.01
    }
}

#[inline]
fn clamp_vec_len(v: Vec2, max_len: f32) -> Vec2 {
    let len = v.length();
    if len > max_len && len > 1e-5 {
        v * (max_len / len)
    } else {
        v
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_motion_blurred_text(
    painter: &Painter,
    pos: Pos2,
    align: Align2,
    text: &str,
    font: FontId,
    color: Color32,
    velocity: Vec2,
    blur_amount: f32,
) {
    let speed = velocity.length();
    if blur_amount > 0.02 && speed > 28.0 {
        let shutter = clamp_vec_len(velocity * (0.022 * blur_amount), 24.0 * blur_amount);
        for &(scale, weight) in &[(-0.90_f32, 0.06_f32), (-0.55, 0.11), (-0.25, 0.18)] {
            let ghost_pos = pos + shutter * scale;
            let alpha = ((color.a() as f32) * weight * blur_amount).clamp(2.0, 120.0) as u8;
            painter.text(
                ghost_pos,
                align,
                text,
                font.clone(),
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
            );
        }
    }
    painter.text(pos, align, text, font, color);
}

pub fn draw_motion_blurred_rect(
    painter: &Painter,
    rect: Rect,
    rounding: u8,
    fill: Color32,
    stroke: Stroke,
    velocity: Vec2,
    blur_amount: f32,
) {
    let speed = velocity.length();
    let cr = CornerRadius::same(rounding);
    if blur_amount > 0.02 && speed > 30.0 {
        let shutter = clamp_vec_len(velocity * (0.020 * blur_amount), 20.0 * blur_amount);
        for &(scale, weight) in &[(-0.85_f32, 0.07_f32), (-0.42, 0.14)] {
            let shifted = rect.translate(shutter * scale);
            let a = ((fill.a() as f32) * weight * blur_amount) as u8;
            if a > 2 {
                painter.rect_filled(
                    shifted,
                    cr,
                    Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), a),
                );
            }
        }
    }
    painter.rect_filled(rect, cr, fill);
    if stroke.width > 0.0 {
        painter.rect_stroke(rect, cr, stroke, egui::StrokeKind::Inside);
    }
}

pub fn contrast_fg(bg: Color32) -> Color32 {
    let lum = 0.299 * (bg.r() as f32) + 0.587 * (bg.g() as f32) + 0.114 * (bg.b() as f32);
    if lum > 135.0 {
        Color32::from_rgb(10, 10, 13)
    } else {
        PURE_WHITE
    }
}

pub fn emit_ui_sfx(ctx: &Context, kind: UiSoundKind) {
    ctx.data_mut(|d| {
        d.insert_temp(egui::Id::new("void_pending_ui_sfx"), kind as u8);
    });
}

pub fn emit_slider_tick(ctx: &Context, norm: f32) {
    let now = ctx.input(|i| i.time);
    let step_idx = (norm.clamp(0.0, 1.0) * 32.0).round() as i32;
    let trigger = ctx.data_mut(|d| {
        let last_step_id = egui::Id::new("void_sfx_sl_step");
        let last_time_id = egui::Id::new("void_sfx_sl_time");
        let prev_step = d.get_temp::<i32>(last_step_id).unwrap_or(-999);
        let prev_time = d.get_temp::<f64>(last_time_id).unwrap_or(0.0);
        if step_idx != prev_step && (now - prev_time) > 0.026 {
            d.insert_temp(last_step_id, step_idx);
            d.insert_temp(last_time_id, now);
            true
        } else {
            false
        }
    });
    if trigger {
        emit_ui_sfx(ctx, UiSoundKind::SliderTick);
    }
}

pub fn emit_scroll_tick(ctx: &Context, scroll_delta_y: f32) {
    if scroll_delta_y.abs() < 3.0 {
        return;
    }
    let now = ctx.input(|i| i.time);
    let fire = ctx.data_mut(|d| {
        let id = egui::Id::new("void_sfx_scroll_ts");
        let prev = d.get_temp::<f64>(id).unwrap_or(0.0);
        if now - prev > 0.065 {
            d.insert_temp(id, now);
            true
        } else {
            false
        }
    });
    if fire {
        emit_ui_sfx(ctx, UiSoundKind::ScrollTick);
    }
}

pub fn take_pending_ui_sfx(ctx: &Context) -> Option<UiSoundKind> {
    ctx.data_mut(|d| {
        let id = egui::Id::new("void_pending_ui_sfx");
        let raw = d.get_temp::<u8>(id)?;
        d.remove::<u8>(id);
        match raw {
            1 => Some(UiSoundKind::SoftTap),
            2 => Some(UiSoundKind::ToggleOn),
            3 => Some(UiSoundKind::ToggleOff),
            4 => Some(UiSoundKind::TabSwitch),
            5 => Some(UiSoundKind::SliderTick),
            6 => Some(UiSoundKind::KeyType),
            7 => Some(UiSoundKind::KeyBackspace),
            8 => Some(UiSoundKind::ScrollTick),
            _ => None,
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub fn soft_pill_button_accent(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    min_size: Vec2,
    active: bool,
    filled_accent: bool,
    accent: Color32,
    bloom: BloomCtx,
) -> Response {
    let font = FontId::proportional(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), PEARL_WHITE);
    let desired = Vec2::new(
        (galley.size().x + 20.0).max(min_size.x),
        (galley.size().y + 10.0).max(min_size.y),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id(id_salt),
        resp.hovered(),
        0.18,
        egui::emath::easing::cubic_out,
    );
    let down = if resp.is_pointer_button_down_on() {
        0.7
    } else {
        0.0
    };
    let draw_rect = rect.shrink(down);
    let r_f32 = (draw_rect.height() * 0.44).clamp(8.0, 16.0);
    let rounding = CornerRadius::same(r_f32 as u8);

    if bloom.is_on() && (filled_accent || (active && hover_t > 0.05)) {
        paint_gaussian_bloom(
            ui.painter(),
            bloom.tex,
            draw_rect,
            accent,
            bloom.strength
                * if filled_accent {
                    0.42 + hover_t * 0.25
                } else {
                    hover_t * 0.25
                },
        );
    }

    let (fill, border_col, text_col) = if filled_accent {
        let boosted = Color32::from_rgb(
            (accent.r() as f32 + (255.0 - accent.r() as f32) * hover_t * 0.18) as u8,
            (accent.g() as f32 + (255.0 - accent.g() as f32) * hover_t * 0.18) as u8,
            (accent.b() as f32 + (255.0 - accent.b() as f32) * hover_t * 0.18) as u8,
        );
        (boosted, Color32::TRANSPARENT, contrast_fg(boosted))
    } else if active {
        (
            Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                (32.0 + hover_t * 20.0) as u8,
            ),
            Color32::from_rgba_unmultiplied(
                accent.r(),
                accent.g(),
                accent.b(),
                (110.0 + hover_t * 60.0) as u8,
            ),
            accent,
        )
    } else {
        let brd_a = (18.0 + hover_t * 42.0) as u8;
        let txt_g = (158.0 + hover_t * 82.0) as u8;
        (
            Color32::from_rgba_unmultiplied(24, 24, 29, (165.0 + hover_t * 50.0) as u8),
            Color32::from_rgba_unmultiplied(255, 255, 255, brd_a),
            Color32::from_gray(txt_g),
        )
    };

    ui.painter().rect_filled(draw_rect, rounding, fill);
    if border_col.a() > 0 {
        ui.painter().rect_stroke(
            draw_rect,
            rounding,
            Stroke::new(1.0_f32, border_col),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(
        draw_rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        text_col,
    );
    if resp.clicked() {
        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
    }
    resp
}

#[allow(clippy::too_many_arguments)]
pub fn soft_icon_button_accent(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    icon: Icon,
    box_size: f32,
    icon_size: f32,
    active: bool,
    primary_circle: bool,
    accent: Color32,
    bloom: BloomCtx,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(box_size), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id(id_salt),
        resp.hovered(),
        0.18,
        egui::emath::easing::cubic_out,
    );
    let scale = 1.0 + hover_t * 0.04 - if resp.is_pointer_button_down_on() { 0.05 } else { 0.0 };
    let center = rect.center();
    let painter = ui.painter();

    if primary_circle {
        let rad = (box_size * 0.5) * scale;
        if bloom.is_on() {
            paint_gaussian_bloom(
                painter,
                bloom.tex,
                Rect::from_center_size(center, Vec2::splat(rad * 2.0)),
                accent,
                bloom.strength * (0.52 + hover_t * 0.35),
            );
        } else if hover_t > 0.01 {
            painter.circle_filled(
                center,
                rad + 3.0 * hover_t,
                Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    (hover_t * 28.0) as u8,
                ),
            );
        }
        painter.circle_filled(center, rad, accent);
        paint_icon(painter, center, icon_size * scale, icon, contrast_fg(accent));
    } else {
        let cr = CornerRadius::same((box_size * 0.34) as u8);
        if active {
            if bloom.is_on() {
                paint_gaussian_bloom(
                    painter,
                    bloom.tex,
                    rect,
                    accent,
                    bloom.strength * (0.30 + hover_t * 0.18),
                );
            }
            // Dark smoked backing guarantees crisp icon contrast even over bright translucent cover shaders!
            painter.rect_filled(
                rect,
                cr,
                Color32::from_rgba_unmultiplied(12, 12, 16, 178),
            );
            painter.rect_filled(
                rect,
                cr,
                Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    (36.0 + hover_t * 22.0) as u8,
                ),
            );
            painter.rect_stroke(
                rect,
                cr,
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 135),
                ),
                egui::StrokeKind::Inside,
            );
        } else if hover_t > 0.01 {
            painter.rect_filled(
                rect,
                cr,
                Color32::from_rgba_unmultiplied(255, 255, 255, (hover_t * 18.0) as u8),
            );
        }
        let icon_col = if active {
            accent
        } else {
            Color32::from_gray((152.0 + hover_t * 92.0) as u8)
        };
        paint_icon(painter, center, icon_size * scale, icon, icon_col);
    }

    if resp.clicked() {
        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
    }

    resp
}

/// Unified Settings Row with BOTH an On/Off toggle switch AND anoptional continuous slider (`min_v..=max_v`)!
#[allow(clippy::too_many_arguments)]
pub fn soft_param_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    enabled: &mut bool,
    slider_opt: Option<(&mut f32, f32, f32)>,
    accent: Color32,
    bloom: BloomCtx,
) -> bool {
    let mut changed = false;
    let desired = Vec2::new(ui.available_width().clamp(180.0, 620.0), 42.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    // Split rect into: Left label+toggle click zone, Middle custom slider (if any), Right toggle capsule
    let sw_w = 36.0;
    let sw_h = 19.0;
    let sw_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 26.0, rect.center().y),
        Vec2::new(sw_w, sw_h),
    );
    let sw_resp = ui
        .interact(
            sw_rect.expand(5.0),
            ui.make_persistent_id((&id_salt, "sw_click")),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if sw_resp.clicked() {
        *enabled = !*enabled;
        emit_ui_sfx(
            ui.ctx(),
            if *enabled {
                UiSoundKind::ToggleOn
            } else {
                UiSoundKind::ToggleOff
            },
        );
        changed = true;
    }

    let sl_w = (rect.width() * 0.22).clamp(52.0, 100.0);
    let pct_w = 40.0;
    let slider_zone_w = if slider_opt.is_some() {
        sl_w + pct_w + 14.0
    } else {
        0.0
    };
    let label_zone = Rect::from_min_max(
        rect.min,
        Pos2::new(
            (rect.right() - 56.0 - slider_zone_w).max(rect.left() + 40.0),
            rect.bottom(),
        ),
    );
    let lbl_resp = ui
        .interact(
            label_zone,
            ui.make_persistent_id((&id_salt, "lbl_click")),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if lbl_resp.clicked() {
        *enabled = !*enabled;
        emit_ui_sfx(
            ui.ctx(),
            if *enabled {
                UiSoundKind::ToggleOn
            } else {
                UiSoundKind::ToggleOff
            },
        );
        changed = true;
    }

    let hovered_any = sw_resp.hovered() || lbl_resp.hovered();
    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "row_h")),
        hovered_any,
        0.16,
        egui::emath::easing::cubic_out,
    );
    let anim_on = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "sw_on")),
        *enabled,
        0.20,
        egui::emath::easing::cubic_out,
    );

    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(12),
        Color32::from_rgba_unmultiplied(255, 255, 255, (13.0 + hover_t * 12.0) as u8),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let text_col = Color32::from_gray((175.0 + anim_on * 58.0 + hover_t * 12.0).min(244.0) as u8);
    let txt_clip = painter.with_clip_rect(label_zone.shrink2(Vec2::new(4.0, 0.0)));
    txt_clip.text(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.8),
        text_col,
    );

    // Inline Continuous Slider + Percentage Readout!
    if let Some((val_ref, min_v, max_v)) = slider_opt {
        let sl_rect = Rect::from_center_size(
            Pos2::new(sw_rect.left() - pct_w - sl_w * 0.5 - 6.0, rect.center().y),
            Vec2::new(sl_w, 24.0),
        );
        let sl_resp = ui
            .interact(
                sl_rect,
                ui.make_persistent_id((&id_salt, "sl_drag")),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(CursorIcon::PointingHand);

        if sl_resp.clicked() || sl_resp.dragged() {
            if let Some(p) = sl_resp.interact_pointer_pos() {
                let norm = ((p.x - sl_rect.left()) / sl_rect.width()).clamp(0.0, 1.0);
                *val_ref = min_v + norm * (max_v - min_v);
                if !*enabled {
                    *enabled = true;
                }
                emit_slider_tick(ui.ctx(), norm);
                changed = true;
            }
        }

        let norm = ((*val_ref - min_v) / (max_v - min_v).max(1e-5)).clamp(0.0, 1.0);
        let sl_cy = sl_rect.center().y;
        let fill_x = sl_rect.left() + sl_rect.width() * norm;
        let active_alpha = if *enabled { 1.0 } else { 0.35 };
        let line_col = Color32::from_rgba_unmultiplied(
            accent.r(),
            accent.g(),
            accent.b(),
            (235.0 * active_alpha) as u8,
        );

        painter.line_segment(
            [Pos2::new(sl_rect.left(), sl_cy), Pos2::new(sl_rect.right(), sl_cy)],
            Stroke::new(2.2_f32, Color32::from_gray(52)),
        );
        if norm > 0.005 {
            painter.line_segment(
                [Pos2::new(sl_rect.left(), sl_cy), Pos2::new(fill_x, sl_cy)],
                Stroke::new(2.2_f32, line_col),
            );
        }
        let dot_r = if sl_resp.hovered() || sl_resp.dragged() {
            4.2
        } else {
            3.0
        };
        painter.circle_filled(
            Pos2::new(fill_x, sl_cy),
            dot_r,
            if *enabled { PURE_WHITE } else { TEXT_DIM },
        );

        let pct = (norm * 100.0).round() as u32;
        painter.text(
            Pos2::new(sw_rect.left() - 10.0, sl_cy),
            Align2::RIGHT_CENTER,
            format!("{pct}%"),
            FontId::monospace(10.0),
            if *enabled { TEXT_SECONDARY } else { TEXT_DIM },
        );
    }

    // Toggle Switch Capsule
    if bloom.is_on() && anim_on > 0.2 {
        paint_gaussian_bloom(
            painter,
            bloom.tex,
            sw_rect,
            accent,
            bloom.strength * anim_on * 0.32,
        );
    }
    let track_col = Color32::from_rgb(
        (36.0 + (accent.r() as f32 - 36.0) * anim_on) as u8,
        (36.0 + (accent.g() as f32 - 36.0) * anim_on) as u8,
        (40.0 + (accent.b() as f32 - 40.0) * anim_on) as u8,
    );
    painter.rect_filled(sw_rect, CornerRadius::same(10), track_col);
    let knob_x = sw_rect.left() + 9.5 + anim_on * (sw_w - 19.0);
    let knob_col = if anim_on > 0.5 {
        contrast_fg(accent)
    } else {
        Color32::from_gray(175)
    };
    painter.circle_filled(Pos2::new(knob_x, sw_rect.center().y), 6.8, knob_col);

    changed
}

/// Deferred slider row (used for UI Scale): updates `pending_val` smoothly while dragging,
/// and returns `(toggle_changed, slider_committed_on_release)` so scale only applies once released!
#[allow(clippy::too_many_arguments)]
pub fn soft_param_row_deferred(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    enabled: &mut bool,
    pending_val: &mut f32,
    min_v: f32,
    max_v: f32,
    accent: Color32,
    bloom: BloomCtx,
) -> (bool, bool) {
    let mut toggle_changed = false;
    let mut committed = false;

    let desired = Vec2::new(ui.available_width().clamp(180.0, 620.0), 42.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());

    let sw_w = 36.0;
    let sw_h = 19.0;
    let sw_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 26.0, rect.center().y),
        Vec2::new(sw_w, sw_h),
    );
    let sw_resp = ui
        .interact(
            sw_rect.expand(5.0),
            ui.make_persistent_id((&id_salt, "dsw_click")),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if sw_resp.clicked() {
        *enabled = !*enabled;
        emit_ui_sfx(
            ui.ctx(),
            if *enabled {
                UiSoundKind::ToggleOn
            } else {
                UiSoundKind::ToggleOff
            },
        );
        toggle_changed = true;
    }

    let sl_w = (rect.width() * 0.22).clamp(52.0, 100.0);
    let pct_w = 40.0;
    let label_zone = Rect::from_min_max(
        rect.min,
        Pos2::new(
            (rect.right() - 56.0 - sl_w - pct_w - 14.0).max(rect.left() + 40.0),
            rect.bottom(),
        ),
    );
    let lbl_resp = ui
        .interact(
            label_zone,
            ui.make_persistent_id((&id_salt, "dlbl_click")),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);
    if lbl_resp.clicked() {
        *enabled = !*enabled;
        emit_ui_sfx(
            ui.ctx(),
            if *enabled {
                UiSoundKind::ToggleOn
            } else {
                UiSoundKind::ToggleOff
            },
        );
        toggle_changed = true;
    }

    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "drow_h")),
        sw_resp.hovered() || lbl_resp.hovered(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let anim_on = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "dsw_on")),
        *enabled,
        0.20,
        egui::emath::easing::cubic_out,
    );

    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(12),
        Color32::from_rgba_unmultiplied(255, 255, 255, (13.0 + hover_t * 12.0) as u8),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );

    let text_col = Color32::from_gray((175.0 + anim_on * 58.0 + hover_t * 12.0).min(244.0) as u8);
    painter
        .with_clip_rect(label_zone.shrink2(Vec2::new(4.0, 0.0)))
        .text(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.8),
            text_col,
        );

    let sl_rect = Rect::from_center_size(
        Pos2::new(sw_rect.left() - pct_w - sl_w * 0.5 - 6.0, rect.center().y),
        Vec2::new(sl_w, 24.0),
    );
    let sl_resp = ui
        .interact(
            sl_rect,
            ui.make_persistent_id((&id_salt, "dsl_drag")),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);

    if sl_resp.dragged() {
        if let Some(p) = sl_resp.interact_pointer_pos() {
            let norm = ((p.x - sl_rect.left()) / sl_rect.width()).clamp(0.0, 1.0);
            *pending_val = min_v + norm * (max_v - min_v);
            emit_slider_tick(ui.ctx(), norm);
        }
    }
    if sl_resp.drag_stopped() {
        if !*enabled {
            *enabled = true;
        }
        emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
        committed = true;
    } else if sl_resp.clicked() {
        if let Some(p) = sl_resp.interact_pointer_pos() {
            let norm = ((p.x - sl_rect.left()) / sl_rect.width()).clamp(0.0, 1.0);
            *pending_val = min_v + norm * (max_v - min_v);
            if !*enabled {
                *enabled = true;
            }
            emit_ui_sfx(ui.ctx(), UiSoundKind::SoftTap);
            committed = true;
        }
    }

    let norm = ((*pending_val - min_v) / (max_v - min_v).max(1e-5)).clamp(0.0, 1.0);
    let sl_cy = sl_rect.center().y;
    let fill_x = sl_rect.left() + sl_rect.width() * norm;
    let active_alpha = if *enabled { 1.0 } else { 0.35 };
    let line_col = Color32::from_rgba_unmultiplied(
        accent.r(),
        accent.g(),
        accent.b(),
        (235.0 * active_alpha) as u8,
    );
    painter.line_segment(
        [Pos2::new(sl_rect.left(), sl_cy), Pos2::new(sl_rect.right(), sl_cy)],
        Stroke::new(2.2_f32, Color32::from_gray(52)),
    );
    if norm > 0.005 {
        painter.line_segment(
            [Pos2::new(sl_rect.left(), sl_cy), Pos2::new(fill_x, sl_cy)],
            Stroke::new(2.2_f32, line_col),
        );
    }
    painter.circle_filled(
        Pos2::new(fill_x, sl_cy),
        if sl_resp.hovered() || sl_resp.dragged() {
            4.5
        } else {
            3.0
        },
        if *enabled { PURE_WHITE } else { TEXT_DIM },
    );

    let pct = (*pending_val * 100.0).round() as u32;
    painter.text(
        Pos2::new(sw_rect.left() - 6.0, sl_cy),
        Align2::RIGHT_CENTER,
        format!("{pct}%"),
        FontId::monospace(10.0),
        if sl_resp.dragged() {
            accent
        } else if *enabled {
            TEXT_SECONDARY
        } else {
            TEXT_DIM
        },
    );

    if bloom.is_on() && anim_on > 0.2 {
        paint_gaussian_bloom(
            painter,
            bloom.tex,
            sw_rect,
            accent,
            bloom.strength * anim_on * 0.32,
        );
    }
    let track_col = Color32::from_rgb(
        (36.0 + (accent.r() as f32 - 36.0) * anim_on) as u8,
        (36.0 + (accent.g() as f32 - 36.0) * anim_on) as u8,
        (40.0 + (accent.b() as f32 - 40.0) * anim_on) as u8,
    );
    painter.rect_filled(sw_rect, CornerRadius::same(10), track_col);
    let knob_x = sw_rect.left() + 9.5 + anim_on * (sw_w - 19.0);
    let d_knob_col = if anim_on > 0.5 {
        contrast_fg(accent)
    } else {
        Color32::from_gray(175)
    };
    painter.circle_filled(Pos2::new(knob_x, sw_rect.center().y), 6.8, d_knob_col);

    (toggle_changed, committed)
}

pub fn handle_frameless_window_resize(ctx: &Context, win_rect: Rect, is_maximized_or_fs: bool) {
    if is_maximized_or_fs {
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let margin = 6.0;
    let left = (pos.x - win_rect.left()).abs() <= margin;
    let right = (pos.x - win_rect.right()).abs() <= margin;
    let top = (pos.y - win_rect.top()).abs() <= margin;
    let bottom = (pos.y - win_rect.bottom()).abs() <= margin;

    let dir_opt = match (left, right, top, bottom) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNwSe)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNeSw)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeNeSw)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeNwSe)),
        (true, _, _, _) => Some((ResizeDirection::West, CursorIcon::ResizeHorizontal)),
        (_, true, _, _) => Some((ResizeDirection::East, CursorIcon::ResizeHorizontal)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeVertical)),
        (_, _, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeVertical)),
        _ => None,
    };

    if let Some((dir, cursor)) = dir_opt {
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.button_pressed(PointerButton::Primary)) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

struct Star3D {
    x: f32,
    y: f32,
    z: f32,
    base_size: f32,
    twinkle_phase: f32,
}

pub struct Starfield3D {
    stars: Vec<Star3D>,
    cam_x: f32,
    cam_y: f32,
    cam_vx: f32,
    cam_vy: f32,
    last_time: f64,
}

impl Starfield3D {
    pub fn new() -> Self {
        let mut stars = Vec::with_capacity(110);
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next_unit = || -> f32 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 40) as u32 as f32) / ((1u32 << 24) as f32)
        };

        for _ in 0..110 {
            stars.push(Star3D {
                x: (next_unit() * 2.0 - 1.0) * 1.25,
                y: (next_unit() * 2.0 - 1.0) * 1.25,
                z: 0.22 + next_unit() * 0.78,
                base_size: 0.50 + next_unit() * 0.80,
                twinkle_phase: next_unit() * std::f32::consts::TAU,
            });
        }

        Self {
            stars,
            cam_x: 0.0,
            cam_y: 0.0,
            cam_vx: 0.0,
            cam_vy: 0.0,
            last_time: 0.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_and_paint(
        &mut self,
        painter: &Painter,
        rect: Rect,
        pointer_pos: Option<Pos2>,
        now: f64,
        audio_rms: f32,
        intensity: f32,
        tint: Color32,
    ) -> bool {
        let intensity = intensity.clamp(0.05, 1.5);
        let dt = if self.last_time > 0.0 {
            (now - self.last_time).clamp(0.001, 0.05) as f32
        } else {
            0.016
        };
        self.last_time = now;

        let parallax_amt = 0.055 * intensity;
        let (target_x, target_y) = if let Some(p) = pointer_pos {
            let nx = ((p.x - rect.center().x) / (rect.width().max(1.0) * 0.5)).clamp(-1.0, 1.0);
            let ny = ((p.y - rect.center().y) / (rect.height().max(1.0) * 0.5)).clamp(-1.0, 1.0);
            (nx * parallax_amt, ny * parallax_amt)
        } else {
            (0.0, 0.0)
        };

        let stiffness = 32.0_f32;
        let damping = 11.5_f32;
        let fx = (target_x - self.cam_x) * stiffness - self.cam_vx * damping;
        let fy = (target_y - self.cam_y) * stiffness - self.cam_vy * damping;
        self.cam_vx += fx * dt;
        self.cam_vy += fy * dt;
        self.cam_x += self.cam_vx * dt;
        self.cam_y += self.cam_vy * dt;

        let cam_speed = (self.cam_vx * self.cam_vx + self.cam_vy * self.cam_vy).sqrt();
        let z_speed = (0.0030 + audio_rms * 0.006) * intensity;
        let cx = rect.center().x;
        let cy = rect.center().y;
        let half_w = rect.width() * 0.5;
        let half_h = rect.height() * 0.5;
        let t = now as f32;

        for star in &mut self.stars {
            star.z -= z_speed * dt;
            if star.z < 0.22 {
                star.z += 0.78;
            }

            let inv_z = 1.0 / star.z;
            let proj_x = (star.x - self.cam_x) * inv_z * 0.58;
            let proj_y = (star.y - self.cam_y) * inv_z * 0.58;

            let sx = cx + proj_x * half_w;
            let sy = cy + proj_y * half_h;
            let pos = Pos2::new(sx, sy);
            if !rect.contains(pos) {
                continue;
            }

            let closeness = ((1.0 - star.z) / 0.78).clamp(0.0, 1.0);
            let twinkle = 0.72 + 0.28 * (t * 0.9 + star.twinkle_phase).sin();
            let alpha = ((18.0 + closeness * 92.0) * twinkle * intensity).clamp(6.0, 145.0) as u8;
            let radius = (star.base_size * (0.55 + closeness * 0.70)).clamp(0.45, 1.5);
            let col = Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), alpha);

            if cam_speed > 0.025 {
                let streak = Vec2::new(self.cam_vx, self.cam_vy) * (inv_z * 3.6);
                let clamped = clamp_vec_len(streak, 3.8);
                if clamped.length() > 0.7 {
                    let trail_alpha = ((alpha as f32) * 0.13).clamp(2.0, 18.0) as u8;
                    painter.line_segment(
                        [pos, pos + clamped],
                        Stroke::new(
                            radius * 0.70,
                            Color32::from_rgba_unmultiplied(tint.r(), tint.g(), tint.b(), trail_alpha),
                        ),
                    );
                }
            }

            painter.circle_filled(pos, radius, col);
        }

        cam_speed > 0.008
    }
}

/// Perceptual relative luminance (0..1) of an sRGB color.
pub fn rel_luminance(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// Negative / inverted ink: crisp dark ink on light backgrounds, bright pearl on dark ones.
pub fn negative_ink(bg_lum: f32) -> Color32 {
    if bg_lum > 0.56 {
        Color32::from_rgb(12, 12, 15)
    } else {
        Color32::from_rgb(244, 244, 248)
    }
}

/// Settings row with a dual-knob range slider (e.g. Diffuse "Speed (min – max)").
#[allow(clippy::too_many_arguments)]
pub fn soft_dual_range_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    min_v: &mut f32,
    max_v: &mut f32,
    lo: f32,
    hi: f32,
    accent: Color32,
) -> bool {
    let mut changed = false;
    let desired = Vec2::new(ui.available_width().clamp(180.0, 620.0), 42.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let sl_w = (rect.width() * 0.34).clamp(76.0, 198.0);
    let sl_rect = Rect::from_min_max(
        Pos2::new(rect.right() - 16.0 - sl_w, rect.center().y - 12.0),
        Pos2::new(rect.right() - 16.0, rect.center().y + 12.0),
    );
    let drag_id = ui.make_persistent_id((&id_salt, "dual_drag"));
    let knob_id = ui.make_persistent_id((&id_salt, "dual_knob"));
    let resp = ui
        .interact(sl_rect, drag_id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);

    let span = (hi - lo).max(1e-5);
    let to_x = |v: f32| sl_rect.left() + ((v - lo) / span).clamp(0.0, 1.0) * sl_rect.width();
    let min_x = to_x(*min_v);
    let max_x = to_x(*max_v);

    if let Some(p) = resp.interact_pointer_pos() {
        if resp.drag_started() || resp.clicked() || resp.is_pointer_button_down_on() {
            let use_max = if resp.drag_started() || resp.clicked() {
                let pick = (p.x - max_x).abs() < (p.x - min_x).abs();
                ui.data_mut(|d| d.insert_temp(knob_id, pick));
                pick
            } else {
                ui.data(|d| d.get_temp::<bool>(knob_id)).unwrap_or(false)
            };
            let v = lo + ((p.x - sl_rect.left()) / sl_rect.width()).clamp(0.0, 1.0) * span;
            let min_gap = span * 0.04;
            if use_max {
                *max_v = v.max(*min_v + min_gap).min(hi);
            } else {
                *min_v = v.min(*max_v - min_gap).max(lo);
            }
            emit_slider_tick(ui.ctx(), ((p.x - sl_rect.left()) / sl_rect.width()).clamp(0.0, 1.0));
            changed = true;
        }
    }

    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "dual_h")),
        resp.hovered() || resp.dragged(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let painter = ui.painter();
    painter.rect_filled(
        rect,
        CornerRadius::same(12),
        Color32::from_rgba_unmultiplied(255, 255, 255, (13.0 + hover_t * 12.0) as u8),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, BORDER_SUBTLE),
        egui::StrokeKind::Inside,
    );
    painter.with_clip_rect(Rect::from_min_max(rect.min, Pos2::new(sl_rect.left() - 8.0, rect.bottom())))
        .text(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.8),
            Color32::from_gray(232),
        );

    let cy = sl_rect.center().y;
    let (min_x, max_x) = (to_x(*min_v), to_x(*max_v));
    painter.line_segment(
        [Pos2::new(sl_rect.left(), cy), Pos2::new(sl_rect.right(), cy)],
        Stroke::new(2.2_f32, Color32::from_gray(52)),
    );
    painter.line_segment(
        [Pos2::new(min_x, cy), Pos2::new(max_x, cy)],
        Stroke::new(3.0_f32, accent),
    );
    let kr = 3.2 + hover_t * 1.0;
    for x in [min_x, max_x] {
        painter.rect_filled(
            Rect::from_center_size(Pos2::new(x, cy), Vec2::new(kr * 0.9, kr * 4.2)),
            CornerRadius::same(2),
            PURE_WHITE,
        );
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_nothing_dot_font_is_valid_and_loadable() {
        assert!(NDOT_FONT_BYTES.len() > 20_000);
        let fd = FontData::from_static(NDOT_FONT_BYTES);
        assert_eq!(&fd.font[0..4], &[0x00, 0x01, 0x00, 0x00]);

        let ctx = Context::default();
        for fc in FontChoice::ALL {
            apply_font_choice(&ctx, fc);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.label("VOID Hi-Fi • Артист ↑ ↓ ← 96kHz/24b");
                });
            });
        }
    }
}
