use eframe::{egui_glow, glow};
use egui::{
    Color32, ColorImage, Context, Painter, Pos2, Rect, TextureHandle, TextureId, TextureOptions,
    Vec2,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffuseGraphicsMode {
    Blur,
    FlutedGlass,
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
    pub is_playing: bool,
    pub has_track: bool,
    pub track_has_cover: bool,
}

/// Native OpenGL Per-Pixel Fragment Shader state for silky 1080p/4K zero-pixelation Diffuse Fluid!
struct GlFluidProgram {
    program: glow::Program,
    vao: glow::VertexArray,
}

static GL_FLUID_CACHE: OnceLock<Mutex<Option<Option<GlFluidProgram>>>> = OnceLock::new();

struct GlSpicyBgProgram {
    program: glow::Program,
    vao: glow::VertexArray,
    tex: glow::Texture,
    uploaded_gen: u64,
}

static GL_SPICY_BG_CACHE: OnceLock<Mutex<Option<Option<GlSpicyBgProgram>>>> = OnceLock::new();

const FLUID_VERT_SRC: &str = r#"#version 330 core
void main() {
    vec2 pos = vec2(
        (gl_VertexID == 1) ? 3.0 : -1.0,
        (gl_VertexID == 2) ? 3.0 : -1.0
    );
    gl_Position = vec4(pos, 0.0, 1.0);
}
"#;

const FLUID_FRAG_SRC: &str = r#"#version 330 core
precision highp float;

uniform vec2 u_screen_px;
uniform vec4 u_shell_px;      // (left, top, right, bottom) in top-down framebuffer pixels
uniform float u_rounding_px;
uniform float u_time;
uniform float u_scale;
uniform float u_bass;
uniform float u_rms;
uniform float u_bounce;
uniform float u_fluted;
uniform float u_perf;
uniform vec3 u_c_primary;
uniform vec3 u_c_secondary;
uniform vec3 u_c_tertiary;
uniform vec3 u_c_deep;

out vec4 out_color;

float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

// Smooth 2D gradient-value noise with C2 quintic interpolation (zero blocky texels!)
float hash21(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float vnoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float silky_fbm(vec2 p, int octaves) {
    float sum = 0.0;
    float amp = 0.54;
    mat2 rot = mat2(0.80, -0.60, 0.60, 0.80);
    for (int i = 0; i < 4; i++) {
        if (i >= octaves) break;
        // Blend quintic noise with ultra-smooth trigonometric silk wave so there are zero sharp corners
        float n = vnoise(p) * 0.72 + (0.5 + 0.5 * sin(p.x * 1.7 + cos(p.y * 1.5))) * 0.28;
        sum += amp * n;
        p = rot * p * 1.92 + vec2(4.7, 2.3);
        amp *= 0.46;
    }
    return sum;
}

void main() {
    vec2 frag_px = vec2(gl_FragCoord.x, u_screen_px.y - gl_FragCoord.y);
    vec2 center_px = 0.5 * (u_shell_px.xy + u_shell_px.zw);
    vec2 half_px = max(0.5 * (u_shell_px.zw - u_shell_px.xy), vec2(1.0));

    float dist = sdRoundedBox(frag_px - center_px, half_px, u_rounding_px);
    float mask = smoothstep(0.75, -0.75, dist);
    if (mask <= 0.002) {
        discard;
    }

    vec2 uv = (frag_px - u_shell_px.xy) / max(u_shell_px.zw - u_shell_px.xy, vec2(1.0));

    // Zoom & vertical bass bounce matching Diffuse Live Beats
    float zoom = 1.0 + max(u_bounce, 0.0) * 0.06;
    uv = (uv - 0.5) / zoom + 0.5;
    uv.y -= u_bounce * 0.018;

    // Optional Fluted Glass (vertical architectural ribbed crystal refraction)
    float glass_sheen = 0.0;
    if (u_fluted > 0.5) {
        float ribs = max(half_px.x * 0.11, 36.0);
        float phase = uv.x * ribs * 6.2831853;
        float lens = sin(phase);
        uv.x += lens * 0.018;
        uv.y += cos(phase) * 0.004;
        glass_sheen = pow(max(0.0, cos(phase)), 3.0) * 0.055 - pow(max(0.0, -cos(phase)), 2.0) * 0.025;
    }

    float aspect = half_px.x / max(half_px.y, 1.0);
    vec2 p = vec2((uv.x - 0.5) * aspect, uv.y - 0.5) * u_scale;

    int oct = (u_perf > 0.5) ? 2 : 3;
    float t = u_time;

    // Silky smooth 2-stage liquid domain warp (Gaussian bell folds — ZERO sharp creases or blocks!)
    vec2 q = vec2(
        silky_fbm(p + vec2(t * 0.31, -t * 0.23), oct),
        silky_fbm(p + vec2(5.2 - t * 0.25, 1.3 + t * 0.29), oct)
    );

    float warp = 2.15 + u_bass * 0.75;
    vec2 r = vec2(
        silky_fbm(p + warp * q + vec2(1.7 + t * 0.19, 9.2), oct),
        silky_fbm(p + warp * q + vec2(8.3, 2.8 - t * 0.17), oct)
    );

    float f = silky_fbm(p + 2.05 * r, oct + 1);

    // Smooth C-infinity Gaussian & Hermite color blending (zero .abs() kinks!)
    float pool = smoothstep(0.16, 0.76, f);
    float d_ridge = f - 0.52;
    float ridge = exp(-d_ridge * d_ridge * 18.0);
    float pocket = smoothstep(0.12, 0.72, r.x * r.y * 1.85);

    vec3 col = mix(u_c_deep, u_c_primary, pool);
    col = mix(col, u_c_secondary, pocket * 0.78);
    col = mix(col, u_c_tertiary, ridge * 0.62);

    // Subtle radial vignette for atmospheric Hi-Fi depth
    float vig = 1.0 - dot(uv - 0.5, uv - 0.5) * 0.28;
    float bright = (0.74 + u_bass * 0.32 + u_rms * 0.16) * vig;
    col = clamp(col * bright + vec3(glass_sheen), vec3(0.015), vec3(0.94));

    // Sub-LSB Interleaved Gradient Noise dithering to eliminate 8-bit monitor banding!
    float ign = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    col += (ign - 0.5) * (1.3 / 255.0);

    out_color = vec4(clamp(col, 0.0, 1.0), mask);
}
"#;

unsafe fn compile_gl_fluid(gl: &glow::Context) -> Option<GlFluidProgram> {
    use glow::HasContext as _;
    let program = gl.create_program().ok()?;
    let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
    gl.shader_source(vs, FLUID_VERT_SRC);
    gl.compile_shader(vs);
    if !gl.get_shader_compile_status(vs) {
        gl.delete_shader(vs);
        gl.delete_program(program);
        return None;
    }

    let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
    gl.shader_source(fs, FLUID_FRAG_SRC);
    gl.compile_shader(fs);
    if !gl.get_shader_compile_status(fs) {
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        gl.delete_program(program);
        return None;
    }

    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.detach_shader(program, vs);
    gl.detach_shader(program, fs);
    gl.delete_shader(vs);
    gl.delete_shader(fs);

    if !gl.get_program_link_status(program) {
        gl.delete_program(program);
        return None;
    }

    let vao = match gl.create_vertex_array() {
        Ok(v) => v,
        Err(_) => {
            gl.delete_program(program);
            return None;
        }
    };
    Some(GlFluidProgram { program, vao })
}

const SPICY_BG_FRAG_SRC: &str = r#"#version 330 core
precision highp float;

uniform sampler2D u_cover_tex;
uniform vec2 u_screen_px;
uniform vec4 u_shell_px;
uniform float u_rounding_px;
uniform float u_time;
uniform float u_bass;
uniform float u_rms;

out vec4 out_color;

float sdRoundedBox(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + vec2(r);
    return min(max(q.x, q.y), 0.0) + length(max(q, 0.0)) - r;
}

vec2 rot2(vec2 p, float a) {
    float c = cos(a);
    float s = sin(a);
    return vec2(p.x * c - p.y * s, p.x * s + p.y * c);
}

void main() {
    vec2 frag_px = vec2(gl_FragCoord.x, u_screen_px.y - gl_FragCoord.y);
    vec2 center_px = 0.5 * (u_shell_px.xy + u_shell_px.zw);
    vec2 half_px = max(0.5 * (u_shell_px.zw - u_shell_px.xy), vec2(1.0));

    float dist = sdRoundedBox(frag_px - center_px, half_px, u_rounding_px);
    float mask = smoothstep(0.75, -0.75, dist);
    if (mask <= 0.002) {
        discard;
    }

    vec2 uv = (frag_px - u_shell_px.xy) / max(u_shell_px.zw - u_shell_px.xy, vec2(1.0));
    float aspect = half_px.x / max(half_px.y, 1.0);
    vec2 centered = vec2((uv.x - 0.5) * aspect, uv.y - 0.5);

    float t = u_time * 0.55;
    float pulse = 1.0 + max(u_bass, 0.0) * 0.045;

    // 3 overlapping counter-rotating blurred cover layers (SpicyLyrics DynamicBackground feel)
    vec2 uv1 = rot2(centered * 0.62 / pulse, t * 0.085) + 0.5;
    vec2 uv2 = rot2((centered - vec2(0.18, -0.14)) * 0.52, -t * 0.068) + 0.5 + vec2(0.12 * sin(t * 0.14), 0.10 * cos(t * 0.11));
    vec2 uv3 = rot2((centered + vec2(-0.16, 0.16)) * 0.44, t * 0.052 + 1.1) + 0.5 + vec2(-0.10 * cos(t * 0.12), 0.12 * sin(t * 0.15));

    vec3 c1 = texture(u_cover_tex, uv1).rgb;
    vec3 c2 = texture(u_cover_tex, uv2).rgb;
    vec3 c3 = texture(u_cover_tex, uv3).rgb;

    vec3 col = c1 * 0.42 + c2 * 0.34 + c3 * 0.24;

    // Boost chromatic richness and apply smooth S-curve contrast
    float lum = dot(col, vec3(0.2126, 0.7152, 0.0722));
    col = clamp(mix(vec3(lum), col, 1.42), 0.0, 1.0);
    col = col * col * (3.0 - 2.0 * col);

    // Soft luminance ceiling (~0.40) so bright album covers remain velvety beneath crisp white lyrics
    float l_post = dot(col, vec3(0.2126, 0.7152, 0.0722));
    float ceiling = 0.40 + u_rms * 0.04;
    if (l_post > ceiling) {
        col *= ceiling / max(l_post, 0.001);
    }

    // Gentle radial depth vignette + subtle reactive warmth
    float vig = 1.0 - dot(uv - 0.5, uv - 0.5) * 0.34;
    col = clamp(col * vig * (0.86 + u_bass * 0.14) + vec3(0.018, 0.020, 0.028), vec3(0.02), vec3(0.76));

    // Sub-LSB dithering to eliminate banding
    float ign = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
    col += (ign - 0.5) * (1.3 / 255.0);

    out_color = vec4(clamp(col, 0.0, 1.0), mask);
}
"#;

unsafe fn compile_gl_spicy_bg(gl: &glow::Context) -> Option<GlSpicyBgProgram> {
    use glow::HasContext as _;
    let program = gl.create_program().ok()?;
    let vs = gl.create_shader(glow::VERTEX_SHADER).ok()?;
    gl.shader_source(vs, FLUID_VERT_SRC);
    gl.compile_shader(vs);
    if !gl.get_shader_compile_status(vs) {
        gl.delete_shader(vs);
        gl.delete_program(program);
        return None;
    }

    let fs = gl.create_shader(glow::FRAGMENT_SHADER).ok()?;
    gl.shader_source(fs, SPICY_BG_FRAG_SRC);
    gl.compile_shader(fs);
    if !gl.get_shader_compile_status(fs) {
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        gl.delete_program(program);
        return None;
    }

    gl.attach_shader(program, vs);
    gl.attach_shader(program, fs);
    gl.link_program(program);
    gl.detach_shader(program, vs);
    gl.detach_shader(program, fs);
    gl.delete_shader(vs);
    gl.delete_shader(fs);

    if !gl.get_program_link_status(program) {
        gl.delete_program(program);
        return None;
    }

    let vao = match gl.create_vertex_array() {
        Ok(v) => v,
        Err(_) => {
            gl.delete_program(program);
            return None;
        }
    };
    let tex = match gl.create_texture() {
        Ok(t) => t,
        Err(_) => {
            gl.delete_vertex_array(vao);
            gl.delete_program(program);
            return None;
        }
    };
    gl.bind_texture(glow::TEXTURE_2D, Some(tex));
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::MIRRORED_REPEAT as i32);
    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::MIRRORED_REPEAT as i32);
    gl.bind_texture(glow::TEXTURE_2D, None);

    Some(GlSpicyBgProgram {
        program,
        vao,
        tex,
        uploaded_gen: 0,
    })
}

fn downsample_and_blur_cover(src_w: usize, src_h: usize, rgba: &[u8], dst_sz: usize) -> Vec<u8> {
    let mut buf = vec![0.0_f32; dst_sz * dst_sz * 4];
    for dy in 0..dst_sz {
        let sy = ((dy * src_h) / dst_sz).min(src_h.saturating_sub(1));
        for dx in 0..dst_sz {
            let sx = ((dx * src_w) / dst_sz).min(src_w.saturating_sub(1));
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

    let mut tmp = vec![0.0_f32; dst_sz * dst_sz * 4];
    let radius = 6_isize;
    for _pass in 0..2 {
        // Horizontal blur
        for y in 0..dst_sz {
            for x in 0..dst_sz {
                let mut acc = [0.0_f32; 3];
                let mut cnt = 0.0_f32;
                for k in -radius..=radius {
                    let sx = (x as isize + k).clamp(0, dst_sz as isize - 1) as usize;
                    let idx = (y * dst_sz + sx) * 4;
                    acc[0] += buf[idx];
                    acc[1] += buf[idx + 1];
                    acc[2] += buf[idx + 2];
                    cnt += 1.0;
                }
                let out_idx = (y * dst_sz + x) * 4;
                tmp[out_idx] = acc[0] / cnt;
                tmp[out_idx + 1] = acc[1] / cnt;
                tmp[out_idx + 2] = acc[2] / cnt;
                tmp[out_idx + 3] = 255.0;
            }
        }
        // Vertical blur
        for y in 0..dst_sz {
            for x in 0..dst_sz {
                let mut acc = [0.0_f32; 3];
                let mut cnt = 0.0_f32;
                for k in -radius..=radius {
                    let sy = (y as isize + k).clamp(0, dst_sz as isize - 1) as usize;
                    let idx = (sy * dst_sz + x) * 4;
                    acc[0] += tmp[idx];
                    acc[1] += tmp[idx + 1];
                    acc[2] += tmp[idx + 2];
                    cnt += 1.0;
                }
                let out_idx = (y * dst_sz + x) * 4;
                buf[out_idx] = acc[0] / cnt;
                buf[out_idx + 1] = acc[1] / cnt;
                buf[out_idx + 2] = acc[2] / cnt;
                buf[out_idx + 3] = 255.0;
            }
        }
    }

    buf.into_iter().map(|v| v.clamp(0.0, 255.0) as u8).collect()
}

#[derive(Clone, Copy)]
struct GpuFluidUniforms {
    palette: CoverPalette,
    time: f32,
    scale: f32,
    bass: f32,
    rms: f32,
    bounce: f32,
    fluted: bool,
    perf: bool,
}

/// Authentic Diffuse Liquid Domain-Warped Fluid (Native Per-Pixel GPU GLSL Shader!) + Gaussian Bloom Engine!
pub struct DiffuseEngine {
    pub current_palette: CoverPalette,
    pub target_palette: CoverPalette,
    pub live_bg_luminance: f32,
    custom_bg_tex: Option<TextureHandle>,
    bloom_tex: Option<TextureHandle>,
    loaded_custom_path: Option<PathBuf>,
    time_accum: f32,
    smooth_bass: f32,
    smooth_rms: f32,
    bounce_offset: f32,
    bounce_vel: f32,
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
            custom_bg_tex: None,
            bloom_tex: None,
            loaded_custom_path: None,
            time_accum: 0.0,
            smooth_bass: 0.0,
            smooth_rms: 0.0,
            bounce_offset: 0.0,
            bounce_vel: 0.0,
            preview_palette: None,
            last_uniforms: GpuFluidUniforms {
                palette: def_pal,
                time: 0.0,
                scale: 2.2,
                bass: 0.0,
                rms: 0.0,
                bounce: 0.0,
                fluted: false,
                perf: false,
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
        let dst = 72_usize;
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
        let sz = 256_usize;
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

    pub fn sync_custom_background(&mut self, ctx: &Context, custom_path: Option<&Path>) {
        let desired = custom_path.map(|p| p.to_path_buf());
        if self.loaded_custom_path == desired {
            return;
        }
        self.loaded_custom_path = desired.clone();
        self.custom_bg_tex = None;

        if let Some(p) = desired {
            if let Ok(bytes) = std::fs::read(&p) {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let resized = img.thumbnail(1600, 1000).to_rgba8();
                    let ci = ColorImage::from_rgba_unmultiplied(
                        [resized.width() as usize, resized.height() as usize],
                        resized.as_raw(),
                    );
                    self.custom_bg_tex =
                        Some(ctx.load_texture("custom_user_bg", ci, TextureOptions::LINEAR));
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
        let _ = self.ensure_bloom_texture(ctx);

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

        let react_mul = if params.live_beats_enabled {
            params.live_beats_strength.clamp(0.0, 1.6)
        } else {
            0.0
        };
        let target_bass = bass_energy * react_mul;
        let target_rms = live_rms * react_mul;

        if target_bass > self.smooth_bass {
            self.smooth_bass += (target_bass - self.smooth_bass) * (1.0 - (-18.0 * dt).exp());
        } else {
            self.smooth_bass += (target_bass - self.smooth_bass) * (1.0 - (-5.5 * dt).exp());
        }
        self.smooth_rms += (target_rms - self.smooth_rms) * (1.0 - (-10.0 * dt).exp());

        let force = (self.smooth_bass - self.bounce_offset) * 180.0 - self.bounce_vel * 16.0;
        self.bounce_vel += force * dt;
        self.bounce_offset = (self.bounce_offset + self.bounce_vel * dt).clamp(-0.08, 1.3);

        // Diffuse SPEED (MIN - MAX): smoothly interpolates between `speed_min` at rest and `speed_max` on beats!
        let s_min = params.speed_min.clamp(0.02, 1.5);
        let s_max = params.speed_max.clamp(s_min, 2.5);
        let beat_drive = (self.smooth_bass * 0.70 + self.smooth_rms * 0.45).clamp(0.0, 1.0);
        let cur_speed = s_min + (s_max - s_min) * beat_drive;
        self.time_accum += dt * cur_speed * 0.65;

        if params.fluid_enabled {
            let p = &self.current_palette;
            let scale = (0.95 + params.fluid_scale.clamp(0.10, 1.50) * 1.85)
                * (1.0 - self.bounce_offset.max(0.0) * 0.06);
            let bright_boost = 0.74 + self.smooth_bass * 0.32 + self.smooth_rms * 0.16;

            // Analytical perceptual luminance estimate of the active fluid palette for UI negative-contrast
            let avg_r = (p.deep[0] * 0.36 + p.primary[0] * 0.34 + p.secondary[0] * 0.16 + p.tertiary[0] * 0.14) * bright_boost;
            let avg_g = (p.deep[1] * 0.36 + p.primary[1] * 0.34 + p.secondary[1] * 0.16 + p.tertiary[1] * 0.14) * bright_boost;
            let avg_b = (p.deep[2] * 0.36 + p.primary[2] * 0.34 + p.secondary[2] * 0.16 + p.tertiary[2] * 0.14) * bright_boost;
            self.live_bg_luminance = (0.2126 * avg_r + 0.7152 * avg_g + 0.0722 * avg_b).clamp(0.02, 0.92);

            self.last_uniforms = GpuFluidUniforms {
                palette: *p,
                time: self.time_accum,
                scale,
                bass: self.smooth_bass,
                rms: self.smooth_rms,
                bounce: self.bounce_offset,
                fluted: params.graphics_mode == DiffuseGraphicsMode::FlutedGlass,
                perf: params.performance_mode,
            };
        } else {
            self.live_bg_luminance = 0.06;
        }

        let pal_settling = (self.current_palette.primary[0] - eff_target.primary[0]).abs() > 0.004
            || (self.current_palette.primary[1] - eff_target.primary[1]).abs() > 0.004
            || (self.current_palette.primary[2] - eff_target.primary[2]).abs() > 0.004;

        // Request fast repaints while music plays, palette morphs, or palette preview is active!
        (params.fluid_enabled && (params.is_playing || pal_settling || preview_active || self.bounce_offset.abs() > 0.005))
            || pal_settling
            || preview_active
    }

    pub fn paint_background(
        &self,
        painter: &Painter,
        shell_rect: Rect,
        rounding: f32,
        use_diffuse_fluid: bool,
        use_custom_bg: bool,
        custom_bg_dim: f32,
    ) {
        if use_custom_bg {
            if let Some(ref custom_tex) = self.custom_bg_tex {
                let zoom = 1.0 + self.bounce_offset.max(0.0) * 0.055;
                let hop_y = -self.bounce_offset * 12.0;
                let inv_zoom = (1.0 / zoom).clamp(0.72, 1.0);
                let uv_pad = (1.0 - inv_zoom) * 0.5;
                let uv_shift_y = (hop_y / shell_rect.height().max(180.0)).clamp(-uv_pad, uv_pad);
                let uv = Rect::from_min_max(
                    Pos2::new(uv_pad, (uv_pad - uv_shift_y).clamp(0.0, 0.45)),
                    Pos2::new(1.0 - uv_pad, (1.0 - uv_pad - uv_shift_y).clamp(0.55, 1.0)),
                );
                let base_v = (1.0 - custom_bg_dim.clamp(0.10, 0.92)) + self.smooth_bass * 0.25;
                let tint_g = (base_v.clamp(0.10, 1.0) * 255.0) as u8;
                paint_rounded_uv_image(
                    painter,
                    custom_tex.id(),
                    shell_rect,
                    rounding,
                    uv,
                    Color32::from_gray(tint_g),
                );
                return;
            }
        }

        if use_diffuse_fluid {
            let uniforms = self.last_uniforms;
            let cb = egui_glow::CallbackFn::new(move |info, glow_painter| {
                let gl: &Arc<glow::Context> = glow_painter.gl();
                let cache_mutex = GL_FLUID_CACHE.get_or_init(|| Mutex::new(None));
                let Ok(mut guard) = cache_mutex.lock() else {
                    return;
                };
                if guard.is_none() {
                    *guard = Some(unsafe { compile_gl_fluid(gl) });
                }
                let Some(Some(ref prog)) = *guard else {
                    return;
                };

                let ppp = info.pixels_per_point;
                let screen_w = info.screen_size_px[0] as f32;
                let screen_h = info.screen_size_px[1] as f32;
                let shell_px = [
                    shell_rect.left() * ppp,
                    shell_rect.top() * ppp,
                    shell_rect.right() * ppp,
                    shell_rect.bottom() * ppp,
                ];
                let round_px = rounding * ppp;

                unsafe {
                    use glow::HasContext as _;
                    gl.enable(glow::BLEND);
                    gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                    gl.use_program(Some(prog.program));
                    gl.bind_vertex_array(Some(prog.vao));

                    let set_1f = |name: &str, v: f32| {
                        if let Some(loc) = gl.get_uniform_location(prog.program, name) {
                            gl.uniform_1_f32(Some(&loc), v);
                        }
                    };
                    let set_3f = |name: &str, c: [f32; 3]| {
                        if let Some(loc) = gl.get_uniform_location(prog.program, name) {
                            gl.uniform_3_f32(Some(&loc), c[0], c[1], c[2]);
                        }
                    };

                    if let Some(loc) = gl.get_uniform_location(prog.program, "u_screen_px") {
                        gl.uniform_2_f32(Some(&loc), screen_w, screen_h);
                    }
                    if let Some(loc) = gl.get_uniform_location(prog.program, "u_shell_px") {
                        gl.uniform_4_f32(
                            Some(&loc),
                            shell_px[0],
                            shell_px[1],
                            shell_px[2],
                            shell_px[3],
                        );
                    }
                    set_1f("u_rounding_px", round_px);
                    set_1f("u_time", uniforms.time);
                    set_1f("u_scale", uniforms.scale);
                    set_1f("u_bass", uniforms.bass);
                    set_1f("u_rms", uniforms.rms);
                    set_1f("u_bounce", uniforms.bounce);
                    set_1f("u_fluted", if uniforms.fluted { 1.0 } else { 0.0 });
                    set_1f("u_perf", if uniforms.perf { 1.0 } else { 0.0 });
                    set_3f("u_c_primary", uniforms.palette.primary);
                    set_3f("u_c_secondary", uniforms.palette.secondary);
                    set_3f("u_c_tertiary", uniforms.palette.tertiary);
                    set_3f("u_c_deep", uniforms.palette.deep);

                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    gl.bind_vertex_array(None);
                    gl.use_program(None);
                }
            });

            painter.add(egui::PaintCallback {
                rect: shell_rect,
                callback: Arc::new(cb),
            });
        }
    }

    pub fn bloom_tex_id(&self) -> Option<TextureId> {
        self.bloom_tex.as_ref().map(|t| t.id())
    }

    /// Renders SpicyLyrics-authentic counter-rotating blurred album cover art shader when cover art is available,
    /// falling back gracefully to Diffuse fluid if no cover art is loaded.
    pub fn paint_spicy_cover_background(&self, painter: &Painter, shell_rect: Rect, rounding: f32) {
        let Some((w, h, ref bytes_arc, gen)) = self.spicy_cover_rgba else {
            self.paint_background(painter, shell_rect, rounding, true, false, 0.0);
            return;
        };
        let bytes_arc = Arc::clone(bytes_arc);
        let time = self.time_accum;
        let bass = self.smooth_bass;
        let rms = self.smooth_rms;

        let cb = egui_glow::CallbackFn::new(move |info, glow_painter| {
            let gl: &Arc<glow::Context> = glow_painter.gl();
            let cache_mutex = GL_SPICY_BG_CACHE.get_or_init(|| Mutex::new(None));
            let Ok(mut guard) = cache_mutex.lock() else {
                return;
            };
            if guard.is_none() {
                *guard = Some(unsafe { compile_gl_spicy_bg(gl) });
            }
            let Some(Some(ref mut prog)) = *guard else {
                return;
            };

            let ppp = info.pixels_per_point;
            let screen_w = info.screen_size_px[0] as f32;
            let screen_h = info.screen_size_px[1] as f32;
            let shell_px = [
                shell_rect.left() * ppp,
                shell_rect.top() * ppp,
                shell_rect.right() * ppp,
                shell_rect.bottom() * ppp,
            ];
            let round_px = rounding * ppp;

            unsafe {
                use glow::HasContext as _;
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(prog.tex));
                if prog.uploaded_gen != gen {
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        w as i32,
                        h as i32,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(&bytes_arc)),
                    );
                    prog.uploaded_gen = gen;
                }

                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                gl.use_program(Some(prog.program));
                gl.bind_vertex_array(Some(prog.vao));

                if let Some(loc) = gl.get_uniform_location(prog.program, "u_cover_tex") {
                    gl.uniform_1_i32(Some(&loc), 0);
                }
                if let Some(loc) = gl.get_uniform_location(prog.program, "u_screen_px") {
                    gl.uniform_2_f32(Some(&loc), screen_w, screen_h);
                }
                if let Some(loc) = gl.get_uniform_location(prog.program, "u_shell_px") {
                    gl.uniform_4_f32(
                        Some(&loc),
                        shell_px[0],
                        shell_px[1],
                        shell_px[2],
                        shell_px[3],
                    );
                }
                if let Some(loc) = gl.get_uniform_location(prog.program, "u_rounding_px") {
                    gl.uniform_1_f32(Some(&loc), round_px);
                }
                if let Some(loc) = gl.get_uniform_location(prog.program, "u_time") {
                    gl.uniform_1_f32(Some(&loc), time);
                }
                if let Some(loc) = gl.get_uniform_location(prog.program, "u_bass") {
                    gl.uniform_1_f32(Some(&loc), bass);
                }
                if let Some(loc) = gl.get_uniform_location(prog.program, "u_rms") {
                    gl.uniform_1_f32(Some(&loc), rms);
                }

                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.bind_vertex_array(None);
                gl.use_program(None);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
        });

        painter.add(egui::PaintCallback {
            rect: shell_rect,
            callback: Arc::new(cb),
        });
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
}
