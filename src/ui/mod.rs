pub mod diffuse;
pub mod icons;
pub mod redesign;
pub mod spicy_karaoke;
pub mod thumb_atlas;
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

pub const BG_SHELL: Color32 = Color32::from_rgb(7, 7, 13);
pub const BG_ELEVATED: Color32 = Color32::from_rgba_premultiplied(20, 20, 24, 215);
pub const BG_HOVER_SOFT: Color32 = Color32::from_rgb(28, 28, 33);
pub const BG_ACTIVE_SOFT: Color32 = Color32::from_rgb(38, 38, 44);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgba_premultiplied(22, 22, 22, 22);
pub const BORDER_SOFT: Color32 = Color32::from_rgba_premultiplied(36, 36, 36, 36);

pub const PURE_WHITE: Color32 = Color32::from_rgb(255, 255, 255);
pub const PEARL_WHITE: Color32 = Color32::from_rgb(236, 236, 240);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(230, 230, 235);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 154, 162);
pub const TEXT_DIM: Color32 = Color32::from_rgb(138, 140, 152);

pub const RADIUS_SM: u8 = 6;
pub const RADIUS_MD: u8 = 10;
pub const RADIUS_LG: u8 = 14;
pub const RADIUS_XL: u8 = 18;

const PANEL_OPACITY_MEM_KEY: &str = "void_panel_opacity";

pub fn set_panel_opacity(ctx: &Context, op: f32) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(PANEL_OPACITY_MEM_KEY), op.clamp(0.0, 1.0)));
}

pub fn current_panel_opacity(ctx: &Context) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(egui::Id::new(PANEL_OPACITY_MEM_KEY)))
        .unwrap_or(0.90)
        .clamp(0.0, 1.0)
}

#[inline]
pub fn panel_surface_alpha(op: f32) -> u8 {
    (op.clamp(0.0, 1.0) * 236.0).round().clamp(0.0, 236.0) as u8
}

#[inline]
pub fn panel_border_alpha(op: f32, hover_t: f32) -> u8 {
    (16.0 + op.clamp(0.0, 1.0) * 14.0 + hover_t * 20.0)
        .round()
        .clamp(0.0, 255.0) as u8
}

fn paint_smoked_glass_row_frame(painter: &Painter, rect: Rect, rounding: u8, hover_t: f32) {
    let op = current_panel_opacity(painter.ctx());
    let base_a = panel_surface_alpha(op) as f32;
    let lift_a = hover_t * 20.0 * op.max(0.25);
    let fill_a = (base_a + lift_a).round().clamp(0.0, 245.0) as u8;
    if fill_a > 0 {
        painter.rect_filled(
            rect,
            CornerRadius::same(rounding),
            Color32::from_rgba_unmultiplied(15, 16, 26, fill_a),
        );
    }
    let brd_a = panel_border_alpha(op, hover_t);
    painter.rect_stroke(
        rect,
        CornerRadius::same(rounding),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, brd_a)),
        egui::StrokeKind::Inside,
    );
}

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
    visuals.window_corner_radius = CornerRadius::same(RADIUS_XL);
    visuals.menu_corner_radius = CornerRadius::same(RADIUS_MD);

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
    let mut sc = egui::style::ScrollStyle::floating();
    sc.bar_width = 5.0;
    sc.floating_width = 3.0;
    sc.floating_allocated_width = 0.0;
    sc.bar_outer_margin = 0.5;
    sc.bar_inner_margin = 2.0;
    sc.dormant_handle_opacity = 0.24;
    sc.active_handle_opacity = 0.85;
    sc.dormant_background_opacity = 0.0;
    sc.active_background_opacity = 0.14;
    style.spacing.scroll = sc;
    ctx.set_style(style);
}

pub fn spicy_bold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("spicy_bold".into()))
}

pub fn ui_semibold_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("ui_semibold".into()))
}

struct CachedIntlFonts {
    regular: Vec<(String, Arc<FontData>)>,
    bold: Vec<(String, Arc<FontData>)>,
}

fn load_cached_intl_fonts() -> &'static CachedIntlFonts {
    static CACHE: std::sync::OnceLock<CachedIntlFonts> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        let try_load = |paths: &[&str]| -> Option<Arc<FontData>> {
            for p in paths {
                if let Ok(bytes) = fs::read(p) {
                    if !bytes.is_empty() {
                        return Some(Arc::new(FontData::from_owned(bytes)));
                    }
                }
            }
            None
        };

        // International fallback chains covering JP (Hiragana/Katakana/Kanji), KR (Hangul),
        // ZH (Simplified/Traditional Han), Arabic/Hebrew/Thai/Indic, and Unicode symbols.
        let regular_specs: &[(&str, &[&str])] = &[
            (
                "intl_jp",
                &[
                    r"C:\Windows\Fonts\YuGothM.ttc",
                    r"C:\Windows\Fonts\YuGothR.ttc",
                    r"C:\Windows\Fonts\meiryo.ttc",
                    r"C:\Windows\Fonts\msgothic.ttc",
                    "/System/Library/Fonts/ヒラギノ角ゴシック W4.ttc",
                    "/System/Library/Fonts/Hiragino Sans GB.ttc",
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansJP-Regular.ttf",
                    "/usr/share/fonts/truetype/takao-gothic/TakaoPGothic.ttf",
                    "/usr/share/fonts/truetype/fonts-japanese-gothic.ttf",
                ],
            ),
            (
                "intl_kr",
                &[
                    r"C:\Windows\Fonts\malgun.ttf",
                    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansKR-Regular.ttf",
                    "/usr/share/fonts/truetype/unfonts-core/UnDotum.ttf",
                ],
            ),
            (
                "intl_zh",
                &[
                    r"C:\Windows\Fonts\msyh.ttc",
                    r"C:\Windows\Fonts\msjh.ttc",
                    r"C:\Windows\Fonts\simhei.ttf",
                    "/System/Library/Fonts/PingFang.ttc",
                    "/System/Library/Fonts/STHeiti Medium.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansSC-Regular.ttf",
                    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
                    "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
                ],
            ),
            (
                "intl_arabic",
                &[
                    r"C:\Windows\Fonts\tahoma.ttf",
                    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
                ],
            ),
            (
                "intl_scripts",
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
                ],
            ),
            (
                "intl_indic",
                &[
                    r"C:\Windows\Fonts\Nirmala.ttc",
                    "/System/Library/Fonts/Kohinoor.ttc",
                    "/System/Library/Fonts/Supplemental/DevanagariMT.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
                ],
            ),
            (
                "intl_symbols",
                &[
                    r"C:\Windows\Fonts\seguisym.ttf",
                    "/System/Library/Fonts/Apple Symbols.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
                ],
            ),
        ];

        let bold_specs: &[(&str, &[&str])] = &[
            (
                "intl_jp_bold",
                &[
                    r"C:\Windows\Fonts\YuGothB.ttc",
                    r"C:\Windows\Fonts\meiryob.ttc",
                    "/System/Library/Fonts/ヒラギノ角ゴシック W6.ttc",
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Bold.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansJP-Bold.ttf",
                ],
            ),
            (
                "intl_kr_bold",
                &[
                    r"C:\Windows\Fonts\malgunbd.ttf",
                    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansKR-Bold.ttf",
                ],
            ),
            (
                "intl_zh_bold",
                &[
                    r"C:\Windows\Fonts\msyhbd.ttc",
                    r"C:\Windows\Fonts\msjhbd.ttc",
                    "/System/Library/Fonts/PingFang.ttc",
                    "/usr/share/fonts/truetype/noto/NotoSansSC-Bold.ttf",
                ],
            ),
        ];

        let mut regular = Vec::new();
        for (name, paths) in regular_specs {
            if let Some(fd) = try_load(paths) {
                regular.push(((*name).to_owned(), fd));
            }
        }
        let mut bold = Vec::new();
        for (name, paths) in bold_specs {
            if let Some(fd) = try_load(paths) {
                bold.push(((*name).to_owned(), fd));
            }
        }
        CachedIntlFonts { regular, bold }
    })
}

pub fn apply_font_choice(ctx: &Context, choice: FontChoice) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "ndot_nothing".to_owned(),
        Arc::new(FontData::from_static(NDOT_FONT_BYTES)),
    );

    let intl = load_cached_intl_fonts();
    for (name, data) in &intl.regular {
        fonts.font_data.insert(name.clone(), Arc::clone(data));
    }
    for (name, data) in &intl.bold {
        fonts.font_data.insert(name.clone(), Arc::clone(data));
    }

    let try_load_first = |paths: &[&str]| -> Option<Vec<u8>> {
        for p in paths {
            if let Ok(b) = fs::read(p) {
                return Some(b);
            }
        }
        None
    };

    // Universal crisp Cyrillic + Latin fallback (loaded once, reused for SoftSans)
    if let Some(base_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        "/usr/share/fonts/TTF/DejaVuSans.ttf",
        "/usr/share/fonts/noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans.ttf",
        "/usr/share/fonts/google-noto/NotoSans-Regular.ttf",
        "/usr/share/fonts/liberation-sans/LiberationSans-Regular.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    ]) {
        fonts.font_data.insert(
            "fallback_segoe".to_owned(),
            Arc::new(FontData::from_owned(base_bytes)),
        );
    }

    // Monospace font (loaded once, reused when TechnicalMono is selected)
    if let Some(mono_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\CascadiaCode.ttf",
        r"C:\Windows\Fonts\CascadiaMono.ttf",
        r"C:\Windows\Fonts\consola.ttf",
        "/System/Library/Fonts/Menlo.ttc",
        "/System/Library/Fonts/SFNSMono.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf",
        "/usr/share/fonts/TTF/DejaVuSansMono.ttf",
        "/usr/share/fonts/dejavu-sans-mono-fonts/DejaVuSansMono.ttf",
        "/usr/share/fonts/liberation-mono/LiberationMono-Regular.ttf",
    ]) {
        fonts.font_data.insert(
            "soft_mono".to_owned(),
            Arc::new(FontData::from_owned(mono_bytes)),
        );
    }

    // Only drop egui's bundled fonts when a system fallback was actually loaded
    // (prevents missing-glyph boxes on minimal Linux distros like Arch/Fedora/NixOS).
    let keep_ubuntu_fallback = !fonts.font_data.contains_key("fallback_segoe");
    let keep_hack_fallback = !fonts.font_data.contains_key("soft_mono");
    if !keep_hack_fallback {
        fonts.font_data.remove("Hack");
    }
    if !keep_ubuntu_fallback {
        fonts.font_data.remove("Ubuntu-Light");
    }
    for chain in fonts.families.values_mut() {
        if !keep_hack_fallback {
            chain.retain(|name| name != "Hack");
        }
        if !keep_ubuntu_fallback {
            chain.retain(|name| name != "Ubuntu-Light");
        }
    }

    let primary_bytes_opt: Option<Vec<u8>> = match choice {
        FontChoice::SoftSans => {
            if fonts.font_data.contains_key("fallback_segoe") {
                None
            } else {
                try_load_first(&[
                    r"C:\Windows\Fonts\arial.ttf",
                    "/System/Library/Fonts/SFNS.ttf",
                    "/System/Library/Fonts/Supplemental/Arial.ttf",
                    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                ])
            }
        }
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
            "/System/Library/Fonts/Supplemental/Trebuchet MS.ttf",
        ]),
        FontChoice::ElegantCandara => try_load_first(&[
            r"C:\Windows\Fonts\Candara.ttf",
            r"C:\Windows\Fonts\corbel.ttf",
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
        FontChoice::TechnicalMono => None,
    };

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.clear();
        if choice == FontChoice::NothingDot {
            prop.push("ndot_nothing".to_owned());
        } else if choice == FontChoice::TechnicalMono && fonts.font_data.contains_key("soft_mono")
        {
            prop.push("soft_mono".to_owned());
        } else if let Some(bytes) = primary_bytes_opt {
            fonts.font_data.insert(
                "selected_primary".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            prop.push("selected_primary".to_owned());
        }
        if fonts.font_data.contains_key("fallback_segoe") {
            prop.push("fallback_segoe".to_owned());
        } else if keep_ubuntu_fallback {
            prop.push("Ubuntu-Light".to_owned());
        }
        for (name, _) in &intl.regular {
            prop.push(name.clone());
        }
        prop.push("emoji-icon-font".to_owned());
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
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/dejavu-sans-fonts/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/google-noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/liberation-sans/LiberationSans-Bold.ttf",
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
    } else if keep_ubuntu_fallback {
        spicy_bold_chain.push("Ubuntu-Light".to_owned());
    }
    for (name, _) in &intl.bold {
        spicy_bold_chain.push(name.clone());
    }
    for (name, _) in &intl.regular {
        spicy_bold_chain.push(name.clone());
    }
    spicy_bold_chain.push("emoji-icon-font".to_owned());
    spicy_bold_chain.push("NotoEmoji-Regular".to_owned());
    fonts
        .families
        .insert(FontFamily::Name("spicy_bold".into()), spicy_bold_chain);

    let mut semibold_chain: Vec<String> = Vec::new();
    if let Some(sb_bytes) = try_load_first(&[
        r"C:\Windows\Fonts\seguisb.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/usr/share/fonts/truetype/noto/NotoSans-SemiBold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ]) {
        fonts.font_data.insert(
            "ui_semibold_primary".to_owned(),
            Arc::new(FontData::from_owned(sb_bytes)),
        );
        semibold_chain.push("ui_semibold_primary".to_owned());
    } else if fonts.font_data.contains_key("spicy_bold_primary") {
        semibold_chain.push("spicy_bold_primary".to_owned());
    }
    if choice != FontChoice::NothingDot && fonts.font_data.contains_key("selected_primary") {
        semibold_chain.push("selected_primary".to_owned());
    }
    if fonts.font_data.contains_key("fallback_segoe") {
        semibold_chain.push("fallback_segoe".to_owned());
    } else if keep_ubuntu_fallback {
        semibold_chain.push("Ubuntu-Light".to_owned());
    }
    for (name, _) in &intl.bold {
        semibold_chain.push(name.clone());
    }
    for (name, _) in &intl.regular {
        semibold_chain.push(name.clone());
    }
    semibold_chain.push("emoji-icon-font".to_owned());
    semibold_chain.push("NotoEmoji-Regular".to_owned());
    fonts
        .families
        .insert(FontFamily::Name("ui_semibold".into()), semibold_chain);

    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.clear();
        if fonts.font_data.contains_key("soft_mono") {
            mono.push("soft_mono".to_owned());
        }
        if fonts.font_data.contains_key("fallback_segoe") {
            mono.push("fallback_segoe".to_owned());
        }
        for (name, _) in &intl.regular {
            mono.push(name.clone());
        }
        mono.push("emoji-icon-font".to_owned());
        mono.push("NotoEmoji-Regular".to_owned());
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
    if blur_amount > 0.02 && speed > 14.0 {
        let shutter = clamp_vec_len(velocity * (0.026 * blur_amount), 30.0 * blur_amount);
        for &(scale, weight) in &[(-0.95_f32, 0.08_f32), (-0.62, 0.14), (-0.34, 0.22), (-0.14, 0.30)] {
            let ghost_pos = pos + shutter * scale;
            let alpha = ((color.a() as f32) * weight * blur_amount).clamp(4.0, 145.0) as u8;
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
    if blur_amount > 0.02 && speed > 14.0 {
        let shutter = clamp_vec_len(velocity * (0.024 * blur_amount), 28.0 * blur_amount);
        let base_a = (fill.a().max(68)) as f32;
        for &(scale, weight) in &[(-0.95_f32, 0.08_f32), (-0.65, 0.14), (-0.38, 0.22), (-0.16, 0.30)] {
            let shifted = rect.translate(shutter * scale);
            let a = (base_a * weight * blur_amount).clamp(3.0, 140.0) as u8;
            painter.rect_filled(
                shifted,
                cr,
                Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), a),
            );
            if stroke.width > 0.0 {
                let sa = ((stroke.color.a().max(48) as f32) * weight * blur_amount).clamp(2.0, 96.0) as u8;
                painter.rect_stroke(
                    shifted,
                    cr,
                    Stroke::new(
                        stroke.width,
                        Color32::from_rgba_unmultiplied(stroke.color.r(), stroke.color.g(), stroke.color.b(), sa),
                    ),
                    egui::StrokeKind::Inside,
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
    // WCAG 2.1 sRGB relative luminance cutoff (~0.179 guarantees >= 4.5:1 contrast for both choices)
    if rel_luminance(bg) > 0.179 {
        Color32::from_rgb(10, 10, 14)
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
    let scrolling_up = scroll_delta_y > 0.0;
    let kind_opt = ctx.data_mut(|d| {
        let ts_id = egui::Id::new("void_sfx_scroll_ts");
        let streak_id = egui::Id::new("void_sfx_scroll_streak");
        let dist_id = egui::Id::new("void_sfx_scroll_dist");
        let prev = d.get_temp::<f64>(ts_id).unwrap_or(0.0);
        let mut streak = d.get_temp::<u32>(streak_id).unwrap_or(0);
        let mut dist = d.get_temp::<f32>(dist_id).unwrap_or(0.0);
        if now - prev > 0.28 {
            streak = 0;
            dist = 0.0;
            d.insert_temp(streak_id, 0_u32);
        }
        dist = (dist + scroll_delta_y.abs()).min(4000.0);
        d.insert_temp(dist_id, dist);

        let is_long_scroll = streak >= 8 || dist >= 420.0;
        let min_gap = if is_long_scroll {
            0.105
        } else if streak >= 3 {
            0.072
        } else {
            0.068
        };
        if now - prev > min_gap {
            streak = streak.saturating_add(1);
            d.insert_temp(ts_id, now);
            d.insert_temp(streak_id, streak);
            let kind = if scroll_delta_y.abs() >= 68.0 && streak <= 2 {
                UiSoundKind::ScrollFlick
            } else if is_long_scroll {
                // Smooth low-fatigue alternating velvet pulse + air whisper on sustained long scrolls
                if (streak % 3) == 0 {
                    UiSoundKind::ScrollLongAir
                } else {
                    UiSoundKind::ScrollLongSoft
                }
            } else if streak >= 3 {
                let step = (streak - 3) % 4;
                if scrolling_up {
                    match step {
                        0 => UiSoundKind::ScrollGlideLow,
                        1 => UiSoundKind::ScrollGlideMid,
                        2 => UiSoundKind::ScrollGlideHigh,
                        _ => UiSoundKind::ScrollGlideMid,
                    }
                } else {
                    match step {
                        0 => UiSoundKind::ScrollGlideHigh,
                        1 => UiSoundKind::ScrollGlideMid,
                        2 => UiSoundKind::ScrollGlideLow,
                        _ => UiSoundKind::ScrollGlideMid,
                    }
                }
            } else if scrolling_up {
                UiSoundKind::ScrollTickUp
            } else {
                UiSoundKind::ScrollTick
            };
            Some(kind)
        } else {
            None
        }
    });
    if let Some(kind) = kind_opt {
        emit_ui_sfx(ctx, kind);
    }
}

#[derive(Clone, Copy, Default)]
pub struct AnchoredMidPan {
    pub anchor: egui::Pos2,
    pub layer: Option<egui::LayerId>,
    pub delta: egui::Vec2,
}

fn apply_anchored_mid_pan_impl(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash,
    allow_v: bool,
    allow_h: bool,
) {
    let delta_key = egui::Id::new("void_mid_pan_delta");
    let target_key = egui::Id::new("void_mid_pan_target_id");
    let Some(pan) = ui.ctx().data(|d| d.get_temp::<AnchoredMidPan>(delta_key)) else {
        return;
    };
    if pan.delta.length_sq() <= 0.001 {
        return;
    }
    let my_id = egui::Id::new("void_mid_pan_sa").with(salt);
    let locked = ui
        .ctx()
        .data(|d| d.get_temp::<Option<egui::Id>>(target_key))
        .flatten();
    if let Some(lock_id) = locked {
        if lock_id != my_id {
            return;
        }
    } else {
        if let Some(req_layer) = pan.layer {
            if req_layer.order != egui::Order::Tooltip && ui.layer_id() != req_layer {
                return;
            }
        }
        if allow_h && !allow_v && pan.delta.x.abs() <= pan.delta.y.abs() {
            return;
        }
        let clip = ui.clip_rect();
        let max_r = ui.max_rect();
        let hit_rect = Rect::from_min_max(
            Pos2::new(
                if allow_h {
                    clip.left()
                } else {
                    clip.left().max(max_r.left())
                },
                if allow_v {
                    clip.top()
                } else {
                    clip.top().max(max_r.top())
                },
            ),
            Pos2::new(
                if allow_h {
                    clip.right()
                } else {
                    clip.right().min(max_r.right())
                },
                if allow_v {
                    clip.bottom()
                } else {
                    clip.bottom().min(max_r.bottom())
                },
            ),
        );
        if !hit_rect.contains(pan.anchor) {
            return;
        }
        ui.ctx().data_mut(|d| d.insert_temp(target_key, Some(my_id)));
    }
    let eff_delta = egui::Vec2::new(
        if allow_h { pan.delta.x } else { 0.0 },
        if allow_v { pan.delta.y } else { 0.0 },
    );
    if eff_delta.length_sq() > 0.0001 {
        ui.scroll_with_delta_animation(eff_delta, egui::style::ScrollAnimation::none());
    }
    ui.ctx().data_mut(|d| d.remove_temp::<AnchoredMidPan>(delta_key));
}

pub fn apply_anchored_mid_pan(ui: &mut egui::Ui, salt: impl std::hash::Hash) {
    apply_anchored_mid_pan_impl(ui, salt, true, false);
}

pub fn apply_anchored_mid_pan_horiz(ui: &mut egui::Ui, salt: impl std::hash::Hash) {
    apply_anchored_mid_pan_impl(ui, salt, false, true);
}

pub fn take_pending_ui_sfx(ctx: &Context) -> Option<UiSoundKind> {
    ctx.data_mut(|d| {
        let id = egui::Id::new("void_pending_ui_sfx");
        let raw = d.get_temp::<u8>(id)?;
        d.remove::<u8>(id);
        UiSoundKind::from_u8(raw)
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
    let font = if active || filled_accent {
        ui_semibold_font(12.0)
    } else {
        FontId::proportional(12.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), PEARL_WHITE);
    let desired = Vec2::new(
        (galley.size().x + 20.0).max(min_size.x),
        (galley.size().y + 10.0).max(min_size.y),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let anim_id = ui.id().with(id_salt);
    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("hov"),
        resp.hovered(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let press_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("prs"),
        resp.is_pointer_button_down_on(),
        0.09,
        egui::emath::easing::cubic_out,
    );
    let active_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("act"),
        active,
        0.18,
        egui::emath::easing::cubic_out,
    );
    let draw_rect = rect.expand(hover_t * 1.1).shrink(press_t * 1.1);
    let r_f32 = (draw_rect.height() * 0.48).clamp(8.0, 16.0);
    let rounding = CornerRadius::same(r_f32 as u8);
    let _ = bloom;

    let op = current_panel_opacity(ui.ctx());
    let (fill, border_col, text_col) = if filled_accent {
        let lift = hover_t * 0.12;
        let dim = press_t * 0.10;
        let r = ((accent.r() as f32 * (1.0 - dim)) + (255.0 - accent.r() as f32) * lift)
            .clamp(0.0, 255.0)
            .round() as u8;
        let g = ((accent.g() as f32 * (1.0 - dim)) + (255.0 - accent.g() as f32) * lift)
            .clamp(0.0, 255.0)
            .round() as u8;
        let b = ((accent.b() as f32 * (1.0 - dim)) + (255.0 - accent.b() as f32) * lift)
            .clamp(0.0, 255.0)
            .round() as u8;
        let fill_a = (236.0 + hover_t * 19.0 - press_t * 20.0)
            .clamp(0.0, 255.0)
            .round() as u8;
        let solid_rgb = Color32::from_rgb(r, g, b);
        (
            Color32::from_rgba_unmultiplied(r, g, b, fill_a),
            Color32::from_rgba_unmultiplied(255, 255, 255, (42.0 + hover_t * 26.0).round() as u8),
            contrast_fg(solid_rgb),
        )
    } else {
        let fill_a =
            ((4.0 + op * 14.0) + active_t * (14.0 + op * 16.0) + hover_t * 15.0 - press_t * 6.0)
                .clamp(0.0, 255.0)
                .round() as u8;
        let brd_a = (16.0 + op * 10.0 + active_t * 48.0 + hover_t * 22.0)
            .clamp(0.0, 255.0)
            .round() as u8;
        let txt_a = (212.0 + active_t * 43.0 + hover_t * 43.0)
            .clamp(0.0, 255.0)
            .round() as u8;
        let tint_t = active_t * 0.45;
        let fr = (255.0 + (accent.r() as f32 - 255.0) * tint_t).round() as u8;
        let fg = (255.0 + (accent.g() as f32 - 255.0) * tint_t).round() as u8;
        let fb = (255.0 + (accent.b() as f32 - 255.0) * tint_t).round() as u8;
        let brd_t = active_t * 0.65;
        let br = (255.0 + (accent.r() as f32 - 255.0) * brd_t).round() as u8;
        let bg = (255.0 + (accent.g() as f32 - 255.0) * brd_t).round() as u8;
        let bb = (255.0 + (accent.b() as f32 - 255.0) * brd_t).round() as u8;
        (
            Color32::from_rgba_unmultiplied(fr, fg, fb, fill_a),
            Color32::from_rgba_unmultiplied(br, bg, bb, brd_a),
            Color32::from_rgba_unmultiplied(255, 255, 255, txt_a),
        )
    };

    ui.painter().rect_filled(draw_rect, rounding, fill);
    if !filled_accent && (active_t > 0.02 || hover_t > 0.02) {
        let sheen_a = ((active_t * 24.0 + hover_t * 18.0) * 0.7).round() as u8;
        if sheen_a > 0 {
            let rim_in = (r_f32 * 0.55).max(5.0);
            if draw_rect.width() > rim_in * 2.0 + 4.0 {
                ui.painter().line_segment(
                    [
                        Pos2::new(draw_rect.left() + rim_in, draw_rect.top() + 1.0),
                        Pos2::new(draw_rect.right() - rim_in, draw_rect.top() + 1.0),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, sheen_a)),
                );
            }
        }
    }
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
pub fn soft_icon_pill_button_accent(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    icon: Icon,
    label: &str,
    min_size: Vec2,
    active: bool,
    filled_accent: bool,
    accent: Color32,
    bloom: BloomCtx,
) -> Response {
    let font = if active || filled_accent {
        ui_semibold_font(12.0)
    } else {
        FontId::proportional(12.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), PEARL_WHITE);
    let icon_sz = (min_size.y * 0.44).clamp(10.5, 14.0);
    let gap = if label.is_empty() { 0.0 } else { 6.0 };
    let content_w = icon_sz + gap + galley.size().x;
    let desired = Vec2::new(
        (content_w + 20.0).max(min_size.x),
        (galley.size().y + 10.0).max(min_size.y),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let anim_id = ui.id().with(id_salt);
    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("hov"),
        resp.hovered(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let press_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("prs"),
        resp.is_pointer_button_down_on(),
        0.09,
        egui::emath::easing::cubic_out,
    );
    let active_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("act"),
        active,
        0.18,
        egui::emath::easing::cubic_out,
    );
    let draw_rect = rect.expand(hover_t * 1.1).shrink(press_t * 1.1);
    let r_f32 = (draw_rect.height() * 0.48).clamp(8.0, 16.0);
    let rounding = CornerRadius::same(r_f32 as u8);
    let _ = bloom;

    let op = current_panel_opacity(ui.ctx());
    let (fill, border_col, text_col) = if filled_accent {
        let lift = hover_t * 0.12;
        let dim = press_t * 0.10;
        let r = ((accent.r() as f32 * (1.0 - dim)) + (255.0 - accent.r() as f32) * lift)
            .clamp(0.0, 255.0)
            .round() as u8;
        let g = ((accent.g() as f32 * (1.0 - dim)) + (255.0 - accent.g() as f32) * lift)
            .clamp(0.0, 255.0)
            .round() as u8;
        let b = ((accent.b() as f32 * (1.0 - dim)) + (255.0 - accent.b() as f32) * lift)
            .clamp(0.0, 255.0)
            .round() as u8;
        let fill_a = (236.0 + hover_t * 19.0 - press_t * 20.0)
            .clamp(0.0, 255.0)
            .round() as u8;
        let solid_rgb = Color32::from_rgb(r, g, b);
        (
            Color32::from_rgba_unmultiplied(r, g, b, fill_a),
            Color32::from_rgba_unmultiplied(255, 255, 255, (42.0 + hover_t * 26.0).round() as u8),
            contrast_fg(solid_rgb),
        )
    } else {
        let fill_a =
            ((4.0 + op * 14.0) + active_t * (14.0 + op * 16.0) + hover_t * 15.0 - press_t * 6.0)
                .clamp(0.0, 255.0)
                .round() as u8;
        let brd_a = (16.0 + op * 10.0 + active_t * 48.0 + hover_t * 22.0)
            .clamp(0.0, 255.0)
            .round() as u8;
        let txt_a = (212.0 + active_t * 43.0 + hover_t * 43.0)
            .clamp(0.0, 255.0)
            .round() as u8;
        let tint_t = active_t * 0.45;
        let fr = (255.0 + (accent.r() as f32 - 255.0) * tint_t).round() as u8;
        let fg = (255.0 + (accent.g() as f32 - 255.0) * tint_t).round() as u8;
        let fb = (255.0 + (accent.b() as f32 - 255.0) * tint_t).round() as u8;
        let brd_t = active_t * 0.65;
        let br = (255.0 + (accent.r() as f32 - 255.0) * brd_t).round() as u8;
        let bg = (255.0 + (accent.g() as f32 - 255.0) * brd_t).round() as u8;
        let bb = (255.0 + (accent.b() as f32 - 255.0) * brd_t).round() as u8;
        (
            Color32::from_rgba_unmultiplied(fr, fg, fb, fill_a),
            Color32::from_rgba_unmultiplied(br, bg, bb, brd_a),
            Color32::from_rgba_unmultiplied(255, 255, 255, txt_a),
        )
    };

    ui.painter().rect_filled(draw_rect, rounding, fill);
    if !filled_accent && (active_t > 0.02 || hover_t > 0.02) {
        let sheen_a = ((active_t * 24.0 + hover_t * 18.0) * 0.7).round() as u8;
        if sheen_a > 0 {
            let rim_in = (r_f32 * 0.55).max(5.0);
            if draw_rect.width() > rim_in * 2.0 + 4.0 {
                ui.painter().line_segment(
                    [
                        Pos2::new(draw_rect.left() + rim_in, draw_rect.top() + 1.0),
                        Pos2::new(draw_rect.right() - rim_in, draw_rect.top() + 1.0),
                    ],
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(255, 255, 255, sheen_a),
                    ),
                );
            }
        }
    }
    if border_col.a() > 0 {
        ui.painter().rect_stroke(
            draw_rect,
            rounding,
            Stroke::new(1.0_f32, border_col),
            egui::StrokeKind::Inside,
        );
    }

    let start_x = draw_rect.center().x - content_w * 0.5;
    let icon_center = Pos2::new(start_x + icon_sz * 0.5, draw_rect.center().y);
    paint_icon(ui.painter(), icon_center, icon_sz, icon, text_col);
    if !label.is_empty() {
        let text_x = start_x + icon_sz + gap;
        ui.painter().text(
            Pos2::new(text_x, draw_rect.center().y),
            Align2::LEFT_CENTER,
            label,
            font,
            text_col,
        );
    }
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
    soft_icon_button_accent_enabled(
        ui,
        id_salt,
        icon,
        box_size,
        icon_size,
        active,
        primary_circle,
        true,
        accent,
        bloom,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn soft_icon_button_accent_enabled(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    icon: Icon,
    box_size: f32,
    icon_size: f32,
    active: bool,
    primary_circle: bool,
    enabled: bool,
    accent: Color32,
    bloom: BloomCtx,
) -> Response {
    if !enabled {
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(box_size), Sense::hover());
        paint_icon(
            ui.painter(),
            rect.center(),
            icon_size,
            icon,
            Color32::from_rgba_unmultiplied(255, 255, 255, 62),
        );
        return resp;
    }

    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(box_size), Sense::click());
    let resp = resp.on_hover_cursor(CursorIcon::PointingHand);

    let anim_id = ui.id().with(id_salt);
    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("hov"),
        resp.hovered(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let press_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("prs"),
        resp.is_pointer_button_down_on(),
        0.09,
        egui::emath::easing::cubic_out,
    );
    let active_t = ui.ctx().animate_bool_with_time_and_easing(
        anim_id.with("act"),
        active,
        0.18,
        egui::emath::easing::cubic_out,
    );
    let scale = 1.0 + hover_t * 0.065 - press_t * 0.09;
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
                bloom.strength * (0.48 + hover_t * 0.35 - press_t * 0.15),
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
        painter.circle_stroke(
            center,
            rad,
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, (42.0 + hover_t * 48.0) as u8),
            ),
        );
        paint_icon(painter, center, icon_size * scale, icon, contrast_fg(accent));
    } else {
        // Unified circular silhouette across hover, press, and active states (no shape snapping)
        let rad = (box_size * 0.48) * (1.0 + hover_t * 0.04 - press_t * 0.07);
        if active_t > 0.01 {
            if bloom.is_on() {
                paint_gaussian_bloom(
                    painter,
                    bloom.tex,
                    Rect::from_center_size(center, Vec2::splat(rad * 2.0)),
                    accent,
                    bloom.strength * (0.30 + hover_t * 0.18) * active_t,
                );
            }
            painter.circle_filled(
                center,
                rad,
                Color32::from_rgba_unmultiplied(12, 12, 16, (176.0 * active_t).round() as u8),
            );
            painter.circle_filled(
                center,
                rad,
                Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    ((36.0 + hover_t * 22.0) * active_t).round() as u8,
                ),
            );
            painter.circle_stroke(
                center,
                rad,
                Stroke::new(
                    1.0_f32,
                    Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        (135.0 * active_t).round() as u8,
                    ),
                ),
            );
        }
        if active_t < 0.99 && (hover_t > 0.01 || press_t > 0.01) {
            let idle_fade = 1.0 - active_t;
            painter.circle_filled(
                center,
                rad,
                Color32::from_rgba_unmultiplied(
                    255,
                    255,
                    255,
                    ((hover_t * 24.0 + press_t * 10.0) * idle_fade).round() as u8,
                ),
            );
        }
        let idle_c = Color32::from_rgba_unmultiplied(
            255,
            255,
            255,
            (188.0 + hover_t * 67.0).clamp(0.0, 255.0).round() as u8,
        );
        let icon_col = Color32::from_rgba_unmultiplied(
            ((idle_c.r() as f32) + ((accent.r() as f32 - idle_c.r() as f32) * active_t)).round() as u8,
            ((idle_c.g() as f32) + ((accent.g() as f32 - idle_c.g() as f32) * active_t)).round() as u8,
            ((idle_c.b() as f32) + ((accent.b() as f32 - idle_c.b() as f32) * active_t)).round() as u8,
            ((idle_c.a() as f32) + ((255.0 - idle_c.a() as f32) * active_t)).round() as u8,
        );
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
    paint_smoked_glass_row_frame(painter, rect, 14, hover_t);

    let text_col = Color32::from_gray((182.0 + anim_on * 58.0 + hover_t * 12.0).min(248.0) as u8);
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

        let sl_hov = ui.ctx().animate_bool_with_time_and_easing(
            ui.make_persistent_id((&id_salt, "sl_hov")),
            sl_resp.hovered() || sl_resp.dragged(),
            0.14,
            egui::emath::easing::cubic_out,
        );
        let norm = ((*val_ref - min_v) / (max_v - min_v).max(1e-5)).clamp(0.0, 1.0);
        let sl_cy = sl_rect.center().y;
        let line_h = 3.5 + sl_hov * 1.5;
        let sl_line = Rect::from_center_size(sl_rect.center(), Vec2::new(sl_rect.width(), line_h));
        let fill_w = sl_line.width() * norm;
        let fill_x = sl_line.left() + fill_w;
        painter.rect_filled(
            sl_line,
            CornerRadius::same(3),
            Color32::from_rgba_unmultiplied(255, 255, 255, 32),
        );
        if fill_w > 1.0 {
            let line_col = if *enabled {
                Color32::from_rgba_unmultiplied(255, 255, 255, 232)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 95)
            };
            painter.rect_filled(
                Rect::from_min_size(sl_line.min, Vec2::new(fill_w, line_h)),
                CornerRadius::same(3),
                line_col,
            );
        }
        let dot_r = 3.8 + sl_hov * 2.0;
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
            if *enabled { PEARL_WHITE } else { TEXT_SECONDARY },
        );
    }

    // Apple Pill Toggle Switch Capsule
    let _ = (accent, bloom);
    let sw_fill_a = (26.0 + anim_on * 226.0).round() as u8;
    let track_col = Color32::from_rgba_unmultiplied(255, 255, 255, sw_fill_a);
    painter.rect_filled(sw_rect, CornerRadius::same(10), track_col);
    let knob_x = sw_rect.left() + 9.5 + anim_on * (sw_w - 19.0);
    let knob_col = if anim_on > 0.5 {
        Color32::from_rgb(12, 12, 20)
    } else {
        PURE_WHITE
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
    paint_smoked_glass_row_frame(painter, rect, 14, hover_t);

    let text_col = Color32::from_gray((182.0 + anim_on * 58.0 + hover_t * 12.0).min(248.0) as u8);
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

    let dsl_hov = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "dsl_hov")),
        sl_resp.hovered() || sl_resp.dragged(),
        0.14,
        egui::emath::easing::cubic_out,
    );
    let norm = ((*pending_val - min_v) / (max_v - min_v).max(1e-5)).clamp(0.0, 1.0);
    let sl_cy = sl_rect.center().y;
    let line_h = 3.5 + dsl_hov * 1.5;
    let sl_line = Rect::from_center_size(sl_rect.center(), Vec2::new(sl_rect.width(), line_h));
    let fill_w = sl_line.width() * norm;
    let fill_x = sl_line.left() + fill_w;
    painter.rect_filled(
        sl_line,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(255, 255, 255, 32),
    );
    if fill_w > 1.0 {
        let line_col = if *enabled {
            Color32::from_rgba_unmultiplied(255, 255, 255, 232)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 95)
        };
        painter.rect_filled(
            Rect::from_min_size(sl_line.min, Vec2::new(fill_w, line_h)),
            CornerRadius::same(3),
            line_col,
        );
    }
    painter.circle_filled(
        Pos2::new(fill_x, sl_cy),
        3.8 + dsl_hov * 2.0,
        if *enabled { PURE_WHITE } else { TEXT_DIM },
    );

    let pct = (*pending_val * 100.0).round() as u32;
    painter.text(
        Pos2::new(sw_rect.left() - 8.0, sl_cy),
        Align2::RIGHT_CENTER,
        format!("{pct}%"),
        FontId::monospace(10.5),
        if sl_resp.dragged() {
            PURE_WHITE
        } else if *enabled {
            PEARL_WHITE
        } else {
            TEXT_SECONDARY
        },
    );

    let _ = (accent, bloom);
    let sw_fill_a = (26.0 + anim_on * 226.0).round() as u8;
    let track_col = Color32::from_rgba_unmultiplied(255, 255, 255, sw_fill_a);
    painter.rect_filled(sw_rect, CornerRadius::same(10), track_col);
    let knob_x = sw_rect.left() + 9.5 + anim_on * (sw_w - 19.0);
    let d_knob_col = if anim_on > 0.5 {
        Color32::from_rgb(12, 12, 20)
    } else {
        PURE_WHITE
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

/// Settings row with a dual-knob range slider (e.g. Diffuse "Speed (min - max)").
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
    let desired = Vec2::new(ui.available_width().max(180.0), 44.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let val_w = 72.0_f32;
    let sl_w = (rect.width() * 0.28).clamp(84.0, 170.0);
    let sl_rect = Rect::from_min_max(
        Pos2::new(rect.right() - 14.0 - val_w - sl_w, rect.center().y - 12.0),
        Pos2::new(rect.right() - 14.0 - val_w, rect.center().y + 12.0),
    );
    let drag_id = ui.make_persistent_id((&id_salt, "dual_drag"));
    let knob_id = ui.make_persistent_id((&id_salt, "dual_knob"));
    let resp = ui
        .interact(sl_rect, drag_id, Sense::click_and_drag())
        .on_hover_cursor(CursorIcon::PointingHand);

    let span = (hi - lo).max(1e-5);
    let min_gap = (span * 0.05).max(0.02).min(span * 0.45);
    *min_v = (*min_v).clamp(lo, (hi - min_gap).max(lo));
    *max_v = (*max_v).clamp((*min_v + min_gap).min(hi), hi);

    let to_x = |v: f32| sl_rect.left() + ((v - lo) / span).clamp(0.0, 1.0) * sl_rect.width();
    let min_x = to_x(*min_v);
    let max_x = to_x(*max_v);

    let ptr_opt = resp
        .interact_pointer_pos()
        .or_else(|| {
            if resp.dragged() {
                ui.ctx().input(|i| i.pointer.latest_pos())
            } else {
                None
            }
        });

    let active_drag = resp.drag_started() || resp.dragged() || resp.clicked();
    if active_drag {
        if let Some(p) = ptr_opt {
            let use_max = if resp.drag_started() || (resp.clicked() && !resp.drag_stopped()) {
                let pick = if p.x >= max_x {
                    true
                } else if p.x <= min_x {
                    false
                } else {
                    (p.x - max_x).abs() < (p.x - min_x).abs()
                };
                ui.data_mut(|d| d.insert_temp(knob_id, pick));
                pick
            } else {
                ui.data(|d| d.get_temp::<bool>(knob_id)).unwrap_or(false)
            };
            let v = lo + ((p.x - sl_rect.left()) / sl_rect.width().max(1.0)).clamp(0.0, 1.0) * span;
            if use_max {
                *max_v = v.clamp((*min_v + min_gap).min(hi), hi);
            } else {
                *min_v = v.clamp(lo, (*max_v - min_gap).max(lo));
            }
            emit_slider_tick(
                ui.ctx(),
                ((p.x - sl_rect.left()) / sl_rect.width().max(1.0)).clamp(0.0, 1.0),
            );
            changed = true;
        }
    }

    let active_knob = ui.data(|d| d.get_temp::<bool>(knob_id));
    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "dual_h")),
        resp.hovered() || resp.dragged(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let painter = ui.painter();
    paint_smoked_glass_row_frame(painter, rect, 14, hover_t);
    painter
        .with_clip_rect(Rect::from_min_max(
            rect.min,
            Pos2::new((sl_rect.left() - 8.0).max(rect.left() + 40.0), rect.bottom()),
        ))
        .text(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.8),
            Color32::from_gray((220.0 + hover_t * 28.0).min(248.0) as u8),
        );

    let cy = sl_rect.center().y;
    let (min_x, max_x) = (to_x(*min_v), to_x(*max_v));
    let line_h = 3.5 + hover_t * 1.5;
    let dr_line = Rect::from_center_size(sl_rect.center(), Vec2::new(sl_rect.width(), line_h));
    painter.rect_filled(
        dr_line,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(255, 255, 255, 32),
    );
    if max_x > min_x + 1.0 {
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(min_x, cy - line_h * 0.5),
                Pos2::new(max_x, cy + line_h * 0.5),
            ),
            CornerRadius::same(3),
            Color32::from_rgba_unmultiplied(255, 255, 255, 232),
        );
    }
    let kr = 4.6 + hover_t * 1.4;
    for (idx, x) in [(false, min_x), (true, max_x)] {
        let is_active_k = resp.dragged() && active_knob == Some(idx);
        if is_active_k || hover_t > 0.1 {
            painter.circle_stroke(
                Pos2::new(x, cy),
                kr + 1.8,
                Stroke::new(
                    1.2_f32,
                    Color32::from_rgba_unmultiplied(
                        accent.r(),
                        accent.g(),
                        accent.b(),
                        if is_active_k { 200 } else { (hover_t * 120.0) as u8 },
                    ),
                ),
            );
        }
        painter.circle_filled(Pos2::new(x, cy), kr, PURE_WHITE);
    }

    painter.text(
        Pos2::new(rect.right() - 14.0, rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{:.2}-{:.2}", *min_v, *max_v),
        FontId::monospace(10.0),
        Color32::from_rgba_unmultiplied(235, 235, 245, 195),
    );
    changed
}

pub fn soft_slider_row(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    label: &str,
    val_ref: &mut f32,
    min_v: f32,
    max_v: f32,
    accent: Color32,
) -> bool {
    let h = 44.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let sl_w = (rect.width() * 0.25).clamp(76.0, 140.0);
    let pct_w = 42.0_f32;
    let sl_rect = Rect::from_center_size(
        Pos2::new(rect.right() - pct_w - sl_w * 0.5 - 14.0, rect.center().y),
        Vec2::new(sl_w, 24.0),
    );
    let resp = ui
        .interact(
            sl_rect,
            ui.make_persistent_id((&id_salt, "ssl_drag")),
            Sense::click_and_drag(),
        )
        .on_hover_cursor(CursorIcon::PointingHand);

    let mut changed = false;
    if resp.clicked() || resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let norm = ((p.x - sl_rect.left()) / sl_rect.width()).clamp(0.0, 1.0);
            *val_ref = min_v + norm * (max_v - min_v);
            emit_slider_tick(ui.ctx(), norm);
            changed = true;
        }
    }

    let hover_t = ui.ctx().animate_bool_with_time_and_easing(
        ui.make_persistent_id((&id_salt, "ssl_h")),
        resp.hovered() || resp.dragged(),
        0.16,
        egui::emath::easing::cubic_out,
    );
    let _ = accent;
    let painter = ui.painter();
    paint_smoked_glass_row_frame(painter, rect, 14, hover_t);

    painter
        .with_clip_rect(Rect::from_min_max(
            rect.min,
            Pos2::new((sl_rect.left() - 8.0).max(rect.left() + 40.0), rect.bottom()),
        ))
        .text(
            Pos2::new(rect.left() + 14.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(12.8),
            Color32::from_gray((220.0 + hover_t * 28.0).min(248.0) as u8),
        );

    let norm = ((*val_ref - min_v) / (max_v - min_v).max(1e-5)).clamp(0.0, 1.0);
    let cy = sl_rect.center().y;
    let line_h = 3.5 + hover_t * 1.5;
    let sl_line = Rect::from_center_size(sl_rect.center(), Vec2::new(sl_rect.width(), line_h));
    let fill_w = sl_line.width() * norm;
    let fill_x = sl_line.left() + fill_w;
    painter.rect_filled(
        sl_line,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(255, 255, 255, 32),
    );
    if fill_w > 1.0 {
        painter.rect_filled(
            Rect::from_min_size(sl_line.min, Vec2::new(fill_w, line_h)),
            CornerRadius::same(3),
            Color32::from_rgba_unmultiplied(255, 255, 255, 232),
        );
    }
    let kr = 4.2 + hover_t * 1.6;
    painter.circle_filled(Pos2::new(fill_x, cy), kr, PURE_WHITE);

    let pct_val = (val_ref.clamp(min_v, max_v) * 100.0).round() as i32;
    painter.text(
        Pos2::new(rect.right() - 14.0, rect.center().y),
        Align2::RIGHT_CENTER,
        format!("{pct_val}%"),
        FontId::monospace(10.5),
        Color32::from_rgba_unmultiplied(235, 235, 245, 195),
    );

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

    #[test]
    fn anchored_mid_pan_locks_distinct_scroll_areas_in_same_parent() {
        let ctx = Context::default();
        let delta_key = egui::Id::new("void_mid_pan_delta");
        let target_key = egui::Id::new("void_mid_pan_target_id");

        let mut left_offset_y = 0.0_f32;
        let mut right_offset_y = 0.0_f32;

        // Frames 1-2 inject anchored mid-pan deltas; Frame 3 settles ScrollArea::begin offset commit
        for (step, (anchor_x, dy)) in [
            (450.0_f32, -120.0_f32),
            (450.0_f32, -80.0_f32),
            (450.0_f32, 0.0_f32),
        ]
        .into_iter()
        .enumerate()
        {
            if dy.abs() > 0.001 {
                ctx.data_mut(|d| {
                    d.insert_temp(
                        delta_key,
                        AnchoredMidPan {
                            anchor: egui::Pos2::new(anchor_x, 200.0),
                            layer: None,
                            delta: egui::Vec2::new(0.0, dy),
                        },
                    );
                });
            }
            let _ = ctx.run(
                egui::RawInput {
                    time: Some(step as f64 * 0.016),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(800.0, 400.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let mut left_ui = ui.new_child(egui::UiBuilder::new().max_rect(
                            egui::Rect::from_min_max(
                                egui::Pos2::new(0.0, 0.0),
                                egui::Pos2::new(200.0, 400.0),
                            ),
                        ));
                        let out_l = egui::ScrollArea::vertical()
                            .id_salt("sb_full_body_scroll")
                            .show(&mut left_ui, |ui| {
                                apply_anchored_mid_pan(ui, "sb_full_body_scroll");
                                ui.allocate_space(egui::Vec2::new(180.0, 2000.0));
                            });
                        left_offset_y = out_l.state.offset.y;

                        let mut right_ui = ui.new_child(egui::UiBuilder::new().max_rect(
                            egui::Rect::from_min_max(
                                egui::Pos2::new(220.0, 0.0),
                                egui::Pos2::new(780.0, 400.0),
                            ),
                        ));
                        let out_r = egui::ScrollArea::vertical()
                            .id_salt("adaptive_list_scroll")
                            .show(&mut right_ui, |ui| {
                                apply_anchored_mid_pan(ui, "adaptive_list_scroll");
                                ui.allocate_space(egui::Vec2::new(500.0, 2000.0));
                            });
                        right_offset_y = out_r.state.offset.y;
                    });
                },
            );
        }

        // Run one more layout frame so scroll_with_delta_animation applies on ScrollArea end/begin
        assert!(
            left_offset_y.abs() < 0.01,
            "Sidebar must NOT steal mid-pan from right pane (got left={left_offset_y})"
        );
        assert!(
            right_offset_y > 150.0,
            "Right pane should receive all mid-pan deltas across frames (got right={right_offset_y})"
        );
        let locked = ctx.data(|d| d.get_temp::<Option<egui::Id>>(target_key)).flatten();
        assert_eq!(locked, Some(egui::Id::new("void_mid_pan_sa").with("adaptive_list_scroll")));
    }

    #[test]
    fn vector_icons_and_ui_symbols_render_cleanly() {
        let ctx = Context::default();
        for fc in FontChoice::ALL {
            apply_font_choice(&ctx, fc);
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.label("• · ± × … ← → ↑ ↓");
                    let p = ui.painter();
                    for ic in [
                        Icon::Sparkle,
                        Icon::Check,
                        Icon::DragGrip,
                        Icon::Play,
                        Icon::Pause,
                        Icon::Shuffle,
                        Icon::Edit,
                        Icon::Refresh,
                        Icon::NavBack,
                    ] {
                        paint_icon(p, Pos2::new(32.0, 32.0), 14.0, ic, PURE_WHITE);
                    }
                });
            });
        }
    }

    #[test]
    fn cjk_and_intl_glyphs_render_without_missing_boxes() {
        let ctx = Context::default();
        apply_font_choice(&ctx, FontChoice::SoftSans);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Привет こんにちは 안녕하세요 你好世界");
            });
        });
        let intl = load_cached_intl_fonts();
        let has_font = |name: &str| intl.regular.iter().any(|(n, _)| n == name);
        let mut samples: Vec<char> = vec!['Я'];
        if has_font("intl_jp") {
            samples.extend(['あ', 'カ', '漢']);
        }
        if has_font("intl_kr") {
            samples.push('한');
        }
        if has_font("intl_zh") {
            samples.push('好');
        }
        let prop_id = FontId::proportional(16.0);
        let bold_id = spicy_bold_font(24.0);
        ctx.fonts(|f| {
            for fid in [&prop_id, &bold_id] {
                let replacement_w = f.glyph_width(fid, '\u{FFFD}');
                for &sample in &samples {
                    let w = f.glyph_width(fid, sample);
                    assert!(
                        w > 0.5 && (w - replacement_w).abs() > 0.01 || w > 6.0,
                        "Missing glyph for '{sample}' in {fid:?}: width={w}"
                    );
                }
            }
        });
    }
}
