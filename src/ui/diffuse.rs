use egui::{
    Color32, ColorImage, Context, CornerRadius, Painter, Pos2, Rect, TextureHandle, TextureId,
    TextureOptions, Vec2,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffuseGraphicsMode {
    Blur,
    FlutedGlass,
    KaraokeCover,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefaultFluidPalette {
    ObsidianMist,
    IndigoSilk,
    WarmAmber,
    SilverMercury,
    EmeraldDeep,
    CrimsonVelvet,
    ArcticCyan,
}

impl DefaultFluidPalette {
    pub const ALL: [DefaultFluidPalette; 7] = [
        DefaultFluidPalette::ObsidianMist,
        DefaultFluidPalette::IndigoSilk,
        DefaultFluidPalette::WarmAmber,
        DefaultFluidPalette::SilverMercury,
        DefaultFluidPalette::EmeraldDeep,
        DefaultFluidPalette::CrimsonVelvet,
        DefaultFluidPalette::ArcticCyan,
    ];

    pub fn label_ru(self) -> &'static str {
        match self {
            DefaultFluidPalette::ObsidianMist => "Обсидиан",
            DefaultFluidPalette::IndigoSilk => "Индиго шёлк",
            DefaultFluidPalette::WarmAmber => "Тёплый янтарь",
            DefaultFluidPalette::SilverMercury => "Жидкое серебро",
            DefaultFluidPalette::EmeraldDeep => "Тёмный изумруд",
            DefaultFluidPalette::CrimsonVelvet => "Алый бархат",
            DefaultFluidPalette::ArcticCyan => "Северный циан",
        }
    }

    pub fn label_en(self) -> &'static str {
        match self {
            DefaultFluidPalette::ObsidianMist => "Obsidian Mist",
            DefaultFluidPalette::IndigoSilk => "Indigo Silk",
            DefaultFluidPalette::WarmAmber => "Warm Amber",
            DefaultFluidPalette::SilverMercury => "Liquid Silver",
            DefaultFluidPalette::EmeraldDeep => "Deep Emerald",
            DefaultFluidPalette::CrimsonVelvet => "Crimson Velvet",
            DefaultFluidPalette::ArcticCyan => "Arctic Cyan",
        }
    }

    pub fn to_cover_palette(self) -> CoverPalette {
        match self {
            DefaultFluidPalette::ObsidianMist => CoverPalette {
                primary: [0.34, 0.34, 0.38],
                secondary: [0.22, 0.22, 0.26],
                tertiary: [0.46, 0.45, 0.50],
                deep: [0.06, 0.06, 0.08],
                accent_ui: [0.92, 0.92, 0.95],
            },
            DefaultFluidPalette::IndigoSilk => CoverPalette {
                primary: [0.40, 0.34, 0.68],
                secondary: [0.22, 0.20, 0.54],
                tertiary: [0.62, 0.54, 0.86],
                deep: [0.07, 0.06, 0.14],
                accent_ui: [0.80, 0.76, 0.99],
            },
            DefaultFluidPalette::WarmAmber => CoverPalette {
                primary: [0.62, 0.42, 0.24],
                secondary: [0.40, 0.24, 0.14],
                tertiary: [0.80, 0.60, 0.38],
                deep: [0.10, 0.06, 0.04],
                accent_ui: [0.99, 0.84, 0.64],
            },
            DefaultFluidPalette::SilverMercury => CoverPalette {
                primary: [0.56, 0.58, 0.64],
                secondary: [0.34, 0.36, 0.42],
                tertiary: [0.74, 0.76, 0.82],
                deep: [0.09, 0.10, 0.13],
                accent_ui: [0.90, 0.94, 1.00],
            },
            DefaultFluidPalette::EmeraldDeep => CoverPalette {
                primary: [0.20, 0.52, 0.42],
                secondary: [0.12, 0.34, 0.30],
                tertiary: [0.42, 0.70, 0.58],
                deep: [0.04, 0.10, 0.08],
                accent_ui: [0.68, 0.96, 0.84],
            },
            DefaultFluidPalette::CrimsonVelvet => CoverPalette {
                primary: [0.60, 0.20, 0.30],
                secondary: [0.36, 0.12, 0.22],
                tertiary: [0.82, 0.40, 0.50],
                deep: [0.10, 0.04, 0.07],
                accent_ui: [0.99, 0.72, 0.78],
            },
            DefaultFluidPalette::ArcticCyan => CoverPalette {
                primary: [0.18, 0.48, 0.64],
                secondary: [0.12, 0.28, 0.48],
                tertiary: [0.42, 0.74, 0.88],
                deep: [0.04, 0.08, 0.13],
                accent_ui: [0.70, 0.92, 1.00],
            },
        }
    }
}

/// Dynamic 4-color palette extracted from the playing track's cover art.
#[derive(Debug, Clone, Copy)]
pub struct CoverPalette {
    pub primary: [f32; 3],
    pub secondary: [f32; 3],
    pub tertiary: [f32; 3],
    pub deep: [f32; 3],
    pub accent_ui: [f32; 3],
}

impl Default for CoverPalette {
    fn default() -> Self {
        DefaultFluidPalette::ObsidianMist.to_cover_palette()
    }
}

impl CoverPalette {
    pub fn from_rgba(width: usize, height: usize, rgba: &[u8]) -> Self {
        if width == 0 || height == 0 || rgba.len() < 4 {
            return Self::default();
        }

        // Extract 4 distinct palette tones from cover art (dominant light/mid, saturated accent, secondary tone, deep shadow)
        let mut buckets = [[0.0_f32; 3]; 4];
        let mut weights = [0.0_f32; 4];

        let step_x = (width / 28).max(1);
        let step_y = (height / 28).max(1);

        for y in (0..height).step_by(step_y) {
            for x in (0..width).step_by(step_x) {
                let idx = (y * width + x) * 4;
                if idx + 3 >= rgba.len() {
                    continue;
                }
                let r = rgba[idx] as f32 / 255.0;
                let g = rgba[idx + 1] as f32 / 255.0;
                let b = rgba[idx + 2] as f32 / 255.0;

                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let sat = if max_c > 0.01 {
                    (max_c - min_c) / max_c
                } else {
                    0.0
                };

                // Classify pixel into 4 tonal/chromatic roles (like Diffuse's palette extractor!)
                let role = if sat > 0.35 && lum > 0.12 && lum < 0.85 {
                    1 // Rich chromatic pocket (like the deep blue-violet lobe in Screenshot 1!)
                } else if lum >= 0.48 {
                    2 // Liquid highlight / crest tone
                } else if lum >= 0.18 {
                    0 // Main liquid body mid-tone
                } else {
                    3 // Deep pool shadow tone
                };

                let w = 0.35 + sat * 1.8;
                buckets[role][0] += r * w;
                buckets[role][1] += g * w;
                buckets[role][2] += b * w;
                weights[role] += w;
            }
        }

        let fallback = Self::default();
        let resolve = |role: usize, def: [f32; 3], sat_mul: f32| -> [f32; 3] {
            if weights[role] > 0.01 {
                let raw = [
                    (buckets[role][0] / weights[role]).clamp(0.0, 1.0),
                    (buckets[role][1] / weights[role]).clamp(0.0, 1.0),
                    (buckets[role][2] / weights[role]).clamp(0.0, 1.0),
                ];
                boost_saturation(raw, sat_mul)
            } else {
                def
            }
        };

        let primary = resolve(0, fallback.primary, 1.15);
        let secondary = resolve(1, primary, 1.35);
        let tertiary = resolve(2, [primary[0] * 1.35, primary[1] * 1.35, primary[2] * 1.35], 1.10);
        let raw_deep = resolve(3, fallback.deep, 1.10);
        let deep = [
            (raw_deep[0] * 0.42).clamp(0.03, 0.18),
            (raw_deep[1] * 0.42).clamp(0.03, 0.18),
            (raw_deep[2] * 0.42).clamp(0.03, 0.20),
        ];

        let accent_ui = normalize_ui_accent(secondary);

        Self {
            primary,
            secondary,
            tertiary,
            deep,
            accent_ui,
        }
    }

    pub fn lerp(&self, target: &Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            primary: lerp3(self.primary, target.primary, t),
            secondary: lerp3(self.secondary, target.secondary, t),
            tertiary: lerp3(self.tertiary, target.tertiary, t),
            deep: lerp3(self.deep, target.deep, t),
            accent_ui: lerp3(self.accent_ui, target.accent_ui, t),
        }
    }

    pub fn accent_color(&self) -> Color32 {
        rgb_f32(self.accent_ui)
    }

    /// Average background luminance [0.0 .. 1.0] for automatic negative-contrast text adaptation!
    #[cfg(test)]
    pub fn average_bg_luminance(&self) -> f32 {
        let avg = [
            self.primary[0] * 0.40 + self.tertiary[0] * 0.30 + self.deep[0] * 0.30,
            self.primary[1] * 0.40 + self.tertiary[1] * 0.30 + self.deep[1] * 0.30,
            self.primary[2] * 0.40 + self.tertiary[2] * 0.30 + self.deep[2] * 0.30,
        ];
        0.2126 * avg[0] + 0.7152 * avg[1] + 0.0722 * avg[2]
    }

    pub fn surface_tint(&self, base_gray: u8, strength: f32) -> Color32 {
        let bg = base_gray as f32 / 255.0;
        let r = (bg * (1.0 - strength) + self.deep[0] * strength).clamp(0.0, 1.0);
        let g = (bg * (1.0 - strength) + self.deep[1] * strength).clamp(0.0, 1.0);
        let b = (bg * (1.0 - strength) + self.deep[2] * strength).clamp(0.0, 1.0);
        rgb_f32([r, g, b])
    }
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

#[inline]
fn rgb_f32(c: [f32; 3]) -> Color32 {
    Color32::from_rgb(
        (c[0].clamp(0.0, 1.0) * 255.0) as u8,
        (c[1].clamp(0.0, 1.0) * 255.0) as u8,
        (c[2].clamp(0.0, 1.0) * 255.0) as u8,
    )
}

fn boost_saturation(c: [f32; 3], factor: f32) -> [f32; 3] {
    let lum = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
    [
        (lum + (c[0] - lum) * factor).clamp(0.03, 0.96),
        (lum + (c[1] - lum) * factor).clamp(0.03, 0.96),
        (lum + (c[2] - lum) * factor).clamp(0.03, 0.96),
    ]
}

fn normalize_ui_accent(c: [f32; 3]) -> [f32; 3] {
    let boosted = boost_saturation(c, 1.25);
    let lum = 0.2126 * boosted[0] + 0.7152 * boosted[1] + 0.0722 * boosted[2];
    if lum < 0.72 {
        let lift = ((0.72 - lum) / (1.0 - lum).max(0.15)).clamp(0.0, 0.82);
        [
            (boosted[0] + (1.0 - boosted[0]) * lift).clamp(0.0, 1.0),
            (boosted[1] + (1.0 - boosted[1]) * lift).clamp(0.0, 1.0),
            (boosted[2] + (1.0 - boosted[2]) * lift).clamp(0.0, 1.0),
        ]
    } else {
        boosted
    }
}

/// Fast, smooth 2D Value-Gradient Noise for authentic domain-warped Diffuse liquid folds (Screenshot 1)!
#[cfg(test)]
#[inline]
fn hash2d(ix: i32, iy: i32) -> f32 {
    let mut n = ix.wrapping_mul(374761393).wrapping_add(iy.wrapping_mul(668265263));
    n = (n ^ (n >> 13)).wrapping_mul(1274126177);
    ((n ^ (n >> 16)) & 0x7FFF_FFFF) as f32 / (0x7FFF_FFFF as f32)
}

#[cfg(test)]
#[inline]
fn smooth_noise(x: f32, y: f32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    // Quintic C2 smoothstep so liquid ridges & contours have zero grid artifacts!
    let ux = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let uy = fy * fy * fy * (fy * (fy * 6.0 - 15.0) + 10.0);

    let v00 = hash2d(ix, iy);
    let v10 = hash2d(ix + 1, iy);
    let v01 = hash2d(ix, iy + 1);
    let v11 = hash2d(ix + 1, iy + 1);

    let a = v00 + (v10 - v00) * ux;
    let b = v01 + (v11 - v01) * ux;
    a + (b - a) * uy
}

#[cfg(test)]
#[inline]
fn fbm2(mut x: f32, mut y: f32) -> f32 {
    let mut sum = 0.0_f32;
    let mut amp = 0.55_f32;
    for _ in 0..3 {
        sum += amp * smooth_noise(x, y);
        // Rotate octave 37 deg so axes never align
        let nx = (x * 0.80 - y * 0.60) * 2.03 + 7.1;
        let ny = (x * 0.60 + y * 0.80) * 2.03 + 3.4;
        x = nx;
        y = ny;
        amp *= 0.48;
    }
    sum
}

pub struct DiffuseUpdateParams {
    pub fluid_enabled: bool,
    pub fluid_scale: f32,
    pub speed_min: f32,
    pub speed_max: f32,
    pub graphics_mode: DiffuseGraphicsMode,
    pub live_beats_enabled: bool,
    pub live_beats_strength: f32,
    pub preserve_after_pause: bool,
    pub default_palette: DefaultFluidPalette,
    pub lock_default_palette: bool,
    pub performance_mode: bool,
    pub brightness: f32,
    pub saturation: f32,
    pub warp_strength: f32,
    pub vignette: f32,
    pub is_playing: bool,
    pub has_track: bool,
    pub track_has_cover: bool,
    pub bloom_enabled: bool,
}

#[inline]
fn mirror_idx(i: isize, len: usize) -> usize {
    if len <= 1 {
        return 0;
    }
    let period = 2 * (len as isize - 1);
    let m = i.rem_euclid(period);
    if m >= len as isize {
        (period - m) as usize
    } else {
        m as usize
    }
}

pub(crate) fn downsample_and_blur_cover(
    src_w: usize,
    src_h: usize,
    rgba: &[u8],
    dst_sz: usize,
) -> Vec<u8> {
    if src_w == 0 || src_h == 0 || dst_sz == 0 {
        return vec![0_u8; dst_sz * dst_sz * 4];
    }

    let mut buf = vec![0.0_f32; dst_sz * dst_sz * 4];
    if let Some(src_img) = image::RgbaImage::from_raw(
        src_w as u32,
        src_h as u32,
        rgba[..(src_w * src_h * 4).min(rgba.len())].to_vec(),
    ) {
        // Crop inward to [0.04..0.96] so thin vinyl/album borders never pollute the color cloud.
        let cx0 = ((src_w as f32) * 0.04).round() as usize;
        let cy0 = ((src_h as f32) * 0.04).round() as usize;
        let (x0, y0, w_crop, h_crop) = if src_w > cx0 * 2 + 1 && src_h > cy0 * 2 + 1 {
            (
                cx0 as u32,
                cy0 as u32,
                (src_w - cx0 * 2) as u32,
                (src_h - cy0 * 2) as u32,
            )
        } else {
            (0_u32, 0_u32, src_w as u32, src_h as u32)
        };
        let cropped = image::imageops::crop_imm(&src_img, x0, y0, w_crop, h_crop);
        let down = image::imageops::resize(
            &*cropped,
            dst_sz as u32,
            dst_sz as u32,
            image::imageops::FilterType::Triangle,
        );
        let raw = down.as_raw();
        for (dst_px, &src_px) in buf.iter_mut().zip(raw.iter()) {
            *dst_px = src_px as f32;
        }
    } else {
        for dy in 0..dst_sz {
            let fy = 0.04 + ((dy as f32 + 0.5) / dst_sz as f32) * 0.92;
            let sy = ((fy * src_h as f32) as usize).min(src_h.saturating_sub(1));
            for dx in 0..dst_sz {
                let fx = 0.04 + ((dx as f32 + 0.5) / dst_sz as f32) * 0.92;
                let sx = ((fx * src_w as f32) as usize).min(src_w.saturating_sub(1));
                let s_idx = (sy * src_w + sx) * 4;
                let d_idx = (dy * dst_sz + dx) * 4;
                if s_idx + 3 < rgba.len() {
                    buf[d_idx] = rgba[s_idx] as f32;
                    buf[d_idx + 1] = rgba[s_idx + 1] as f32;
                    buf[d_idx + 2] = rgba[s_idx + 2] as f32;
                    buf[d_idx + 3] = 255.0;
                }
            }
        }
    }

    // 3-pass separable box blur with mirrored boundaries approximates a smooth Gaussian kernel.
    // On 64x64, radius = 9 gives sigma ~= 9.5 texels, removing sharp edges and seams upfront.
    let mut tmp = vec![0.0_f32; dst_sz * dst_sz * 4];
    let radius = ((dst_sz as isize * 9 + 32) / 64).clamp(1, 16);
    let inv_w = 1.0_f32 / (2 * radius + 1) as f32;
    for _pass in 0..3 {
        // Horizontal blur
        for y in 0..dst_sz {
            let row = y * dst_sz;
            let mut acc = [0.0_f32; 3];
            for k in -radius..=radius {
                let sx = mirror_idx(k, dst_sz);
                let idx = (row + sx) * 4;
                acc[0] += buf[idx];
                acc[1] += buf[idx + 1];
                acc[2] += buf[idx + 2];
            }
            for x in 0..dst_sz {
                let out_idx = (row + x) * 4;
                tmp[out_idx] = acc[0] * inv_w;
                tmp[out_idx + 1] = acc[1] * inv_w;
                tmp[out_idx + 2] = acc[2] * inv_w;
                tmp[out_idx + 3] = 255.0;

                let rem_x = mirror_idx(x as isize - radius, dst_sz);
                let add_x = mirror_idx(x as isize + radius + 1, dst_sz);
                let r_idx = (row + rem_x) * 4;
                let a_idx = (row + add_x) * 4;
                acc[0] += buf[a_idx] - buf[r_idx];
                acc[1] += buf[a_idx + 1] - buf[r_idx + 1];
                acc[2] += buf[a_idx + 2] - buf[r_idx + 2];
            }
        }
        // Vertical blur
        for x in 0..dst_sz {
            let mut acc = [0.0_f32; 3];
            for k in -radius..=radius {
                let sy = mirror_idx(k, dst_sz);
                let idx = (sy * dst_sz + x) * 4;
                acc[0] += tmp[idx];
                acc[1] += tmp[idx + 1];
                acc[2] += tmp[idx + 2];
            }
            for y in 0..dst_sz {
                let out_idx = (y * dst_sz + x) * 4;
                buf[out_idx] = acc[0] * inv_w;
                buf[out_idx + 1] = acc[1] * inv_w;
                buf[out_idx + 2] = acc[2] * inv_w;
                buf[out_idx + 3] = 255.0;

                let rem_y = mirror_idx(y as isize - radius, dst_sz);
                let add_y = mirror_idx(y as isize + radius + 1, dst_sz);
                let r_idx = (rem_y * dst_sz + x) * 4;
                let a_idx = (add_y * dst_sz + x) * 4;
                acc[0] += tmp[a_idx] - tmp[r_idx];
                acc[1] += tmp[a_idx + 1] - tmp[r_idx + 1];
                acc[2] += tmp[a_idx + 2] - tmp[r_idx + 2];
            }
        }
    }

    buf.into_iter().map(|v| v.clamp(0.0, 255.0) as u8).collect()
}

#[derive(Clone, Copy)]
struct GpuFluidUniforms {
    mode: DiffuseGraphicsMode,
    fluted: bool,
    perf: bool,
    brightness: f32,
    saturation: f32,
    warp_strength: f32,
    vignette: f32,
}

/// Authentic Diffuse palette + GPU uniform exporter for the WGSL compositor pipeline.
pub struct DiffuseEngine {
    pub current_palette: CoverPalette,
    pub target_palette: CoverPalette,
    pub live_bg_luminance: f32,
    bloom_tex: Option<TextureHandle>,
    loaded_custom_path: Option<PathBuf>,
    custom_bg_rgba: Option<(usize, usize, Arc<Vec<u8>>, u64)>,
    custom_bg_gen: u64,
    time_accum: f32,
    beat: crate::audio::spectrum::BeatReactiveState,
    preview_palette: Option<(CoverPalette, f32)>,
    last_uniforms: GpuFluidUniforms,
    spicy_cover_rgba: Option<(usize, usize, Arc<Vec<u8>>, u64)>,
    spicy_cover_gen: u64,
}

impl DiffuseEngine {
    pub fn new() -> Self {
        let def_pal = CoverPalette::default();
        Self {
            current_palette: def_pal,
            target_palette: def_pal,
            live_bg_luminance: 0.10,
            bloom_tex: None,
            loaded_custom_path: None,
            custom_bg_rgba: None,
            custom_bg_gen: 0,
            time_accum: 0.0,
            beat: crate::audio::spectrum::BeatReactiveState::default(),
            preview_palette: None,
            last_uniforms: GpuFluidUniforms {
                mode: DiffuseGraphicsMode::Blur,
                fluted: false,
                perf: false,
                brightness: 1.0,
                saturation: 1.0,
                warp_strength: 1.0,
                vignette: 0.28,
            },
            spicy_cover_rgba: None,
            spicy_cover_gen: 0,
        }
    }

    pub fn set_cover_art_rgba(&mut self, w: usize, h: usize, rgba: &[u8]) {
        if w == 0 || h == 0 || rgba.len() < 4 {
            self.spicy_cover_rgba = None;
            return;
        }
        let dst = 64_usize;
        let blurred = downsample_and_blur_cover(w, h, rgba, dst);
        self.spicy_cover_gen = self.spicy_cover_gen.wrapping_add(1).max(1);
        self.spicy_cover_rgba = Some((dst, dst, Arc::new(blurred), self.spicy_cover_gen));
    }

    pub fn clear_cover_art(&mut self) {
        self.spicy_cover_rgba = None;
    }

    pub fn ensure_bloom_texture(&mut self, ctx: &Context) -> TextureId {
        if let Some(ref tex) = self.bloom_tex {
            return tex.id();
        }
        let sz = 128_usize;
        let mut rgba = vec![0_u8; sz * sz * 4];
        let half = (sz as f32 - 1.0) * 0.5;

        for y in 0..sz {
            for x in 0..sz {
                let dx = (x as f32 - half) / half;
                let dy = (y as f32 - half) / half;
                let r2 = dx * dx + dy * dy;
                let alpha_f = if r2 >= 1.0 {
                    0.0
                } else {
                    let r = r2.sqrt();
                    let psf = 0.58 * (-r2 * 5.2).exp() + 0.42 * (-r2 * 1.85).exp();
                    let t = (1.0 - r).clamp(0.0, 1.0);
                    let window = t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
                    psf * window
                };
                let dither = (((x.wrapping_mul(73856093) ^ y.wrapping_mul(19349663)) & 255)
                    as f32
                    / 255.0
                    - 0.5)
                    * 0.8;
                let a = (alpha_f * 255.0 + dither).clamp(0.0, 255.0).round() as u8;
                let idx = (y * sz + x) * 4;
                rgba[idx] = 255;
                rgba[idx + 1] = 255;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = a;
            }
        }

        let img = ColorImage::from_rgba_unmultiplied([sz, sz], &rgba);
        let handle = ctx.load_texture("gaussian_soft_bloom", img, TextureOptions::LINEAR);
        let id = handle.id();
        self.bloom_tex = Some(handle);
        id
    }

    pub fn set_target_palette(&mut self, palette: CoverPalette) {
        self.target_palette = palette;
    }

    pub fn reset_to_default(&mut self, def: DefaultFluidPalette) {
        self.target_palette = def.to_cover_palette();
    }

    /// Shows an immediate live preview of a newly selected DefaultFluidPalette even while a cover-art track plays!
    pub fn trigger_palette_preview(&mut self, def: DefaultFluidPalette) {
        self.preview_palette = Some((def.to_cover_palette(), 3.2));
    }

    pub fn sync_custom_background(&mut self, custom_path: Option<&Path>) {
        let desired = custom_path.map(|p| p.to_path_buf());
        if self.loaded_custom_path == desired {
            return;
        }
        self.loaded_custom_path = desired.clone();
        self.custom_bg_rgba = None;

        if let Some(p) = desired {
            if let Ok(bytes) = std::fs::read(&p) {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let resized = img.thumbnail(1600, 1000).to_rgba8();
                    let w = resized.width() as usize;
                    let h = resized.height() as usize;
                    self.custom_bg_gen = self.custom_bg_gen.wrapping_add(1).max(1);
                    self.custom_bg_rgba =
                        Some((w, h, Arc::new(resized.into_raw()), self.custom_bg_gen));
                }
            }
        }
    }

    pub fn update(
        &mut self,
        ctx: &Context,
        dt: f32,
        bass_energy: f32,
        live_rms: f32,
        params: &DiffuseUpdateParams,
    ) -> bool {
        let dt = dt.clamp(0.001, 0.04);
        if params.bloom_enabled {
            let _ = self.ensure_bloom_texture(ctx);
        } else {
            self.bloom_tex = None;
        }

        // Respect palette preview, lock_default_palette, missing cover art, and preserve_after_pause!
        let mut preview_active = false;
        let eff_target = if let Some((pal, ref mut rem)) = self.preview_palette {
            *rem -= dt;
            if *rem <= 0.0 {
                self.preview_palette = None;
            } else {
                preview_active = true;
            }
            pal
        } else if !params.fluid_enabled
            || params.lock_default_palette
            || !params.has_track
            || !params.track_has_cover
            || (!params.is_playing && !params.preserve_after_pause)
        {
            params.default_palette.to_cover_palette()
        } else {
            self.target_palette
        };

        let pal_alpha = 1.0 - (-3.6 * dt).exp();
        self.current_palette = self.current_palette.lerp(&eff_target, pal_alpha);

        self.beat.step(
            dt,
            bass_energy,
            live_rms,
            params.is_playing,
            params.live_beats_enabled,
            params.live_beats_strength,
        );

        // Diffuse SPEED (MIN - MAX): accelerates smoothly with detected BPM / beat tempo
        // while keeping brightness pulses crisp on rapid beats.
        let cur_speed = self.beat.diffuse_speed(params.speed_min, params.speed_max);
        self.time_accum += dt * cur_speed * 0.65;

        if params.fluid_enabled {
            let p = &self.current_palette;
            let bright_boost =
                (0.74 + self.beat.smooth_bass * 0.34 + self.beat.smooth_rms * 0.16)
                    * params.brightness.clamp(0.35, 1.55);

            // Analytical perceptual luminance estimate of the active fluid palette for UI negative-contrast
            let avg_r = (p.deep[0] * 0.36 + p.primary[0] * 0.34 + p.secondary[0] * 0.16 + p.tertiary[0] * 0.14) * bright_boost;
            let avg_g = (p.deep[1] * 0.36 + p.primary[1] * 0.34 + p.secondary[1] * 0.16 + p.tertiary[1] * 0.14) * bright_boost;
            let avg_b = (p.deep[2] * 0.36 + p.primary[2] * 0.34 + p.secondary[2] * 0.16 + p.tertiary[2] * 0.14) * bright_boost;
            self.live_bg_luminance = (0.2126 * avg_r + 0.7152 * avg_g + 0.0722 * avg_b).clamp(0.02, 0.92);

            self.last_uniforms = GpuFluidUniforms {
                mode: params.graphics_mode,
                fluted: params.graphics_mode == DiffuseGraphicsMode::FlutedGlass,
                perf: params.performance_mode,
                brightness: params.brightness.clamp(0.35, 1.55),
                saturation: params.saturation.clamp(0.0, 1.75),
                warp_strength: params.warp_strength.clamp(0.25, 1.90),
                vignette: params.vignette.clamp(0.0, 0.85),
            };
        } else {
            self.live_bg_luminance = 0.06;
            self.last_uniforms.mode = params.graphics_mode;
            self.last_uniforms.fluted = params.graphics_mode == DiffuseGraphicsMode::FlutedGlass;
        }

        let pal_settling = (self.current_palette.primary[0] - eff_target.primary[0]).abs() > 0.004
            || (self.current_palette.primary[1] - eff_target.primary[1]).abs() > 0.004
            || (self.current_palette.primary[2] - eff_target.primary[2]).abs() > 0.004;

        // Request fast repaints while music plays, palette morphs, or palette preview is active!
        (params.fluid_enabled && (params.is_playing || pal_settling || preview_active || self.beat.bounce_offset.abs() > 0.005))
            || pal_settling
            || preview_active
    }

    pub fn effective_target_palette(&self, params: &DiffuseUpdateParams) -> CoverPalette {
        if let Some((pal, rem)) = self.preview_palette {
            if rem > 0.0 {
                return pal;
            }
        }
        if !params.fluid_enabled
            || params.lock_default_palette
            || !params.has_track
            || !params.track_has_cover
            || (!params.is_playing && !params.preserve_after_pause)
        {
            params.default_palette.to_cover_palette()
        } else {
            self.target_palette
        }
    }

    pub fn live_bass(&self) -> f32 {
        self.beat.smooth_bass
    }

    pub fn live_bounce(&self) -> f32 {
        self.beat.bounce_offset
    }

    pub fn has_custom_bg(&self) -> bool {
        self.custom_bg_rgba.is_some()
    }

    pub fn export_gpu_state(
        &self,
        params: &DiffuseUpdateParams,
        custom_bg_dim: f32,
    ) -> crate::gpu::scene::DiffuseGpuState {
        let base_scale = 0.95 + params.fluid_scale.clamp(0.10, 1.50) * 1.85;
        crate::gpu::scene::DiffuseGpuState {
            palette: self.current_palette,
            target_palette: self.effective_target_palette(params),
            lock_default_palette: params.lock_default_palette,
            time: self.time_accum,
            scale: base_scale,
            bass: self.beat.smooth_bass,
            rms: self.beat.smooth_rms,
            bounce: self.beat.bounce_offset,
            speed_min: params.speed_min,
            speed_max: params.speed_max,
            live_beats_enabled: params.live_beats_enabled,
            live_beats_strength: params.live_beats_strength,
            fluted: self.last_uniforms.fluted,
            perf: self.last_uniforms.perf,
            brightness: self.last_uniforms.brightness,
            saturation: self.last_uniforms.saturation,
            warp_strength: self.last_uniforms.warp_strength,
            vignette: self.last_uniforms.vignette,
            has_cover: params.has_track && params.track_has_cover,
            spicy_cover_rgba: self.spicy_cover_rgba.clone(),
            custom_bg_rgba: self.custom_bg_rgba.clone(),
            custom_bg_dim: custom_bg_dim.clamp(0.10, 0.92),
        }
    }

    pub fn bloom_tex_id(&self) -> Option<TextureId> {
        self.bloom_tex.as_ref().map(|t| t.id())
    }
}

/// Renders ANY texture (Cover Art, Mini Player Screen, Diffuse Background, Custom Wallpaper) with TRUE rounded corners!
/// Eliminates square corner artifacts in both Mini Player and Cover Art!
pub fn paint_rounded_uv_image(
    painter: &Painter,
    tex_id: TextureId,
    rect: Rect,
    corner_radius: f32,
    uv_rect: Rect,
    tint: Color32,
) {
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return;
    }
    let r = corner_radius
        .min(rect.width() * 0.5)
        .min(rect.height() * 0.5)
        .max(0.0);

    if r < 0.5 {
        let mut mesh = egui::Mesh::with_texture(tex_id);
        mesh.add_rect_with_uv(rect, uv_rect, tint);
        painter.add(egui::Shape::mesh(mesh));
        return;
    }

    let mut mesh = egui::Mesh::with_texture(tex_id);
    let center = rect.center();

    let uv_at = |p: Pos2| -> Pos2 {
        let nx = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        let ny = ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        Pos2::new(
            uv_rect.left() + nx * uv_rect.width(),
            uv_rect.top() + ny * uv_rect.height(),
        )
    };

    mesh.vertices.push(egui::epaint::Vertex {
        pos: center,
        uv: uv_at(center),
        color: tint,
    });

    // 4 rounded corners, 7 arc steps each -> 28 smooth perimeter vertices
    let corners = [
        (
            Pos2::new(rect.right() - r, rect.top() + r),
            -std::f32::consts::FRAC_PI_2,
            0.0_f32,
        ),
        (
            Pos2::new(rect.right() - r, rect.bottom() - r),
            0.0_f32,
            std::f32::consts::FRAC_PI_2,
        ),
        (
            Pos2::new(rect.left() + r, rect.bottom() - r),
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        ),
        (
            Pos2::new(rect.left() + r, rect.top() + r),
            std::f32::consts::PI,
            3.0 * std::f32::consts::FRAC_PI_2,
        ),
    ];

    let steps_per_corner = 7_usize;
    for &(cc, a0, a1) in &corners {
        for s in 0..=steps_per_corner {
            let t = s as f32 / steps_per_corner as f32;
            let ang = a0 + (a1 - a0) * t;
            let p = Pos2::new(cc.x + ang.cos() * r, cc.y + ang.sin() * r);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: p,
                uv: uv_at(p),
                color: tint,
            });
        }
    }

    let perim_count = (mesh.vertices.len() - 1) as u32;
    for i in 1..=perim_count {
        let next = if i == perim_count { 1 } else { i + 1 };
        mesh.indices.extend_from_slice(&[0, i, next]);
    }

    painter.add(egui::Shape::mesh(mesh));
}

/// Soft 4-layer feathered ambient shadow for album covers over Diffuse / Mini DAP backgrounds.
#[allow(dead_code)]
pub fn paint_cover_ambient_shadow(
    painter: &Painter,
    rect: Rect,
    corner_radius: u8,
    opacity_scale: f32,
) {
    let s = opacity_scale.clamp(0.0, 1.0);
    let ease = s * s;
    if ease < 0.005 {
        return;
    }
    const LAYERS: [(f32, f32, u8, f32); 4] = [
        (14.0, 12.0, 10, 4.0),
        (9.5, 8.5, 7, 7.0),
        (5.5, 5.5, 4, 11.0),
        (2.0, 2.5, 2, 14.0),
    ];
    for &(expand_px, dy_px, r_add, base_a) in &LAYERS {
        let a = (base_a * ease).round().clamp(0.0, 255.0) as u8;
        if a > 0 {
            painter.rect_filled(
                rect.expand(expand_px).translate(Vec2::new(0.0, dy_px)),
                CornerRadius::same(corner_radius.saturating_add(r_add)),
                Color32::from_rgba_unmultiplied(0, 0, 0, a),
            );
        }
    }
}

pub fn paint_gaussian_bloom(
    painter: &Painter,
    bloom_tex_opt: Option<TextureId>,
    rect: Rect,
    color: Color32,
    intensity: f32,
) {
    let intensity = intensity.clamp(0.0, 1.5);
    if intensity < 0.015 {
        return;
    }
    let Some(tex_id) = bloom_tex_opt else {
        return;
    };

    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));

    // 1. Outer atmospheric halo (delicate, zero foggy blotches)
    let spread_x = (rect.width() * 0.28).clamp(16.0, 62.0);
    let spread_y = (rect.height() * 0.70).clamp(16.0, 52.0);
    let outer_rect = rect.expand2(Vec2::new(spread_x, spread_y));
    let outer_alpha = (intensity * 36.0).clamp(2.0, 58.0) as u8;
    let outer_tint = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), outer_alpha);

    let mut mesh = egui::Mesh::with_texture(tex_id);
    mesh.add_rect_with_uv(outer_rect, uv, outer_tint);

    // 2. Tight luminous inner core warmed 28% toward pure white
    let core_x = (rect.height() * 0.42).clamp(10.0, 24.0);
    let core_y = (rect.height() * 0.46).clamp(10.0, 24.0);
    let core_rect = rect.expand2(Vec2::new(core_x, core_y));
    let core_alpha = (intensity * 52.0).clamp(3.0, 76.0) as u8;
    let cr = (color.r() as f32 * 0.72 + 255.0 * 0.28).round() as u8;
    let cg = (color.g() as f32 * 0.72 + 255.0 * 0.28).round() as u8;
    let cb = (color.b() as f32 * 0.72 + 255.0 * 0.28).round() as u8;
    let core_tint = Color32::from_rgba_unmultiplied(cr, cg, cb, core_alpha);
    mesh.add_rect_with_uv(core_rect, uv, core_tint);

    painter.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_warped_noise_and_palette_extraction_are_bounded() {
        let mut rgba = Vec::with_capacity(8 * 8 * 4);
        for i in 0..64 {
            if i < 32 {
                rgba.extend_from_slice(&[235, 68, 120, 255]);
            } else {
                rgba.extend_from_slice(&[42, 65, 195, 255]);
            }
        }
        let pal = CoverPalette::from_rgba(8, 8, &rgba);
        assert!(pal.average_bg_luminance() >= 0.0 && pal.average_bg_luminance() <= 1.0);
        let n = fbm2(1.4, 2.7);
        assert!((0.0..=1.5).contains(&n));
    }

    #[test]
    fn export_gpu_state_clamps_custom_dim() {
        let eng = DiffuseEngine::new();
        let params = DiffuseUpdateParams {
            fluid_enabled: true,
            fluid_scale: 1.0,
            speed_min: 0.25,
            speed_max: 0.9,
            graphics_mode: DiffuseGraphicsMode::Blur,
            live_beats_enabled: true,
            live_beats_strength: 1.0,
            preserve_after_pause: true,
            default_palette: DefaultFluidPalette::IndigoSilk,
            lock_default_palette: false,
            performance_mode: false,
            brightness: 1.0,
            saturation: 1.0,
            warp_strength: 1.0,
            vignette: 0.28,
            is_playing: true,
            has_track: false,
            track_has_cover: false,
            bloom_enabled: true,
        };
        let gpu = eng.export_gpu_state(&params, 0.99);
        assert!((gpu.custom_bg_dim - 0.92).abs() < 1e-5);
        assert!(!gpu.has_cover);
    }

    #[test]
    fn downsample_and_blur_cover_crops_borders_and_smooths_64x64() {
        let src_sz = 128_usize;
        let mut raw = vec![0_u8; src_sz * src_sz * 4];
        for y in 0..src_sz {
            for x in 0..src_sz {
                let i = (y * src_sz + x) * 4;
                let border = x < 4 || x >= src_sz - 4 || y < 4 || y >= src_sz - 4;
                let rgb = if border {
                    [255, 255, 255]
                } else if x < src_sz / 2 {
                    [240, 20, 110]
                } else {
                    [20, 190, 240]
                };
                raw[i] = rgb[0];
                raw[i + 1] = rgb[1];
                raw[i + 2] = rgb[2];
                raw[i + 3] = 255;
            }
        }

        let dst = 64_usize;
        let out = downsample_and_blur_cover(src_sz, src_sz, &raw, dst);
        assert_eq!(out.len(), dst * dst * 4);

        // Top-left corner should reflect interior magenta, not the cropped 4px white border.
        assert!(
            out[0] > 200 && out[1] < 45,
            "border leaked into top-left: {:?}",
            &out[0..3]
        );

        let mut max_step = 0_i32;
        for y in 0..dst {
            for x in 0..dst - 1 {
                let a = (y * dst + x) * 4;
                let b = (y * dst + x + 1) * 4;
                for c in 0..3 {
                    max_step = max_step.max((out[a + c] as i32 - out[b + c] as i32).abs());
                }
            }
        }
        assert!(
            max_step <= 12,
            "64x64 pre-blurred cover has overly sharp gradient: max_step={max_step}"
        );
    }
}
