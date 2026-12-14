use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct DiffuseFluidUniforms {
    /// [time, scale, bass, rms]
    pub v0: [f32; 4],
    /// [bounce, perf, brightness, saturation]
    pub v1: [f32; 4],
    /// [warp, shell_aspect, unused, unused]
    pub v2: [f32; 4],
    pub c_primary: [f32; 4],
    pub c_secondary: [f32; 4],
    pub c_tertiary: [f32; 4],
    pub c_deep: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct DiffuseSpicyUniforms {
    /// [time, scale, bass, rms]
    pub v0: [f32; 4],
    /// [bounce, has_cover, brightness, saturation]
    pub v1: [f32; 4],
    /// [warp, shell_aspect, perf, unused]
    pub v2: [f32; 4],
    pub c_primary: [f32; 4],
    pub c_secondary: [f32; 4],
    pub c_tertiary: [f32; 4],
    pub c_deep: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct BgCompositeUniforms {
    /// [screen_w_px, screen_h_px, mode_id (0=Solid,1=LibGlow,2=Fluid,3=Spicy,4=Custom), rounding_px]
    pub screen: [f32; 4],
    /// [shell_left_px, shell_top_px, shell_right_px, shell_bottom_px]
    pub shell_px: [f32; 4],
    /// [time, bass, rms, bounce]
    pub audio: [f32; 4],
    /// [fluted, brightness, vignette, custom_bg_dim]
    pub style: [f32; 4],
    /// [star_enabled, star_intensity, pointer_x_norm, pointer_y_norm]
    pub star_ctrl: [f32; 4],
    /// [star_r, star_g, star_b, star_time]
    pub star_accent: [f32; 4],
    pub glow_primary: [f32; 4],
    pub glow_secondary: [f32; 4],
    pub glow_tertiary: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct KaraokeBlurUniforms {
    /// [dir_x, dir_y, blur_radius_px, intensity]
    pub params: [f32; 4],
    /// [tex_w, tex_h, additive_glow, edge_fade]
    pub dest_info: [f32; 4],
    /// [vp_left_px, vp_top_px, vp_right_px, vp_bottom_px]
    pub vp_px: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct UiBlitUniforms {
    /// [stage_u0, stage_v0, stage_u1, stage_v1]
    pub stage_uv: [f32; 4],
    /// [blur_dx_uv, blur_dy_uv, active_flag, 0.0]
    pub vel_uv: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct CoverBorderUniforms {
    /// [screen_w_dp, screen_h_dp, outer_left_dp, outer_top_dp]
    pub screen_outer: [f32; 4],
    /// [outer_right_dp, outer_bottom_dp, ppp, unused]
    pub outer_br: [f32; 4],
    /// [inner_left_dp, inner_top_dp, inner_right_dp, inner_bottom_dp]
    pub inner_rect: [f32; 4],
    /// [corner_radius_dp, time, bass, bloom_strength]
    pub anim: [f32; 4],
    pub c_primary: [f32; 4],
    pub c_secondary: [f32; 4],
    pub c_tertiary: [f32; 4],
    pub c_accent: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct VisualizerUniforms {
    /// [screen_w_dp, screen_h_dp, bar_left_dp, bar_top_dp]
    pub screen_bar: [f32; 4],
    /// [bar_right_dp, bar_bottom_dp, pad_dp, progress]
    pub bar_br: [f32; 4],
    /// [style_id, vis_enabled, seek_enabled, height]
    pub mode: [f32; 4],
    /// [sensitivity, line_thickness, hover_t, show_seek_dot]
    pub opts: [f32; 4],
    /// [compact, bloom_strength, time, max_energy]
    pub timing: [f32; 4],
    pub accent_rgba: [f32; 4],
    pub unplayed_rgba: [f32; 4],
    /// 32 smoothed FFT bands packed as 8x vec4<f32>
    pub bands: [[f32; 4]; 8],
}

const _: () = assert!(std::mem::size_of::<DiffuseFluidUniforms>() % 16 == 0);
const _: () = assert!(std::mem::size_of::<DiffuseSpicyUniforms>() % 16 == 0);
const _: () = assert!(std::mem::size_of::<BgCompositeUniforms>() % 16 == 0);
const _: () = assert!(std::mem::size_of::<KaraokeBlurUniforms>() % 16 == 0);
const _: () = assert!(std::mem::size_of::<UiBlitUniforms>() % 16 == 0);
const _: () = assert!(std::mem::size_of::<CoverBorderUniforms>() % 16 == 0);
const _: () = assert!(std::mem::size_of::<VisualizerUniforms>() % 16 == 0);

pub const DIFFUSE_FLUID_WGSL: &str = r#"
struct DiffuseFluidUniforms {
    v0: vec4<f32>,
    v1: vec4<f32>,
    v2: vec4<f32>,
    c_primary: vec4<f32>,
    c_secondary: vec4<f32>,
    c_tertiary: vec4<f32>,
    c_deep: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: DiffuseFluidUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn hash21(p_in: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p_in.x, p_in.y, p_in.x) * 0.1031);
    p3 = p3 + vec3<f32>(dot(p3, vec3<f32>(p3.y, p3.z, p3.x) + vec3<f32>(33.33, 33.33, 33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = p - i;
    let u_w = f * f * f * (f * (f * 6.0 - vec2<f32>(15.0, 15.0)) + vec2<f32>(10.0, 10.0));
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    let ab = a + (b - a) * u_w.x;
    let cd = c + (d - c) * u_w.x;
    return ab + (cd - ab) * u_w.y;
}

fn silky_fbm(p_in: vec2<f32>, octaves: i32) -> f32 {
    var sum = 0.0;
    var amp = 0.54;
    var p = p_in;
    for (var i: i32 = 0; i < octaves; i = i + 1) {
        let trig = 0.5 + 0.5 * sin(p.x * 1.7 + cos(p.y * 1.5));
        let n = vnoise(p) * 0.72 + trig * 0.28;
        sum = sum + amp * n;
        let rx = 0.80 * p.x + 0.60 * p.y;
        let ry = -0.60 * p.x + 0.80 * p.y;
        p = vec2<f32>(rx, ry) * 1.92 + vec2<f32>(4.7, 2.3);
        amp = amp * 0.46;
    }
    return sum;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let time = u.v0.x;
    let scale = u.v0.y;
    let bass = u.v0.z;
    let bounce = u.v1.x;
    let perf = u.v1.y;
    let sat = u.v1.w;
    let warp_in = u.v2.x;
    let aspect = max(u.v2.y, 0.25);

    var uv = in.uv;
    let zoom = 1.0 + max(bounce, 0.0) * 0.095 + max(bass, 0.0) * 0.035;
    uv = (uv - 0.5) / zoom + 0.5;
    uv.y = uv.y - bounce * 0.024;

    let p = vec2<f32>((uv.x - 0.5) * aspect, uv.y - 0.5) * scale;
    let oct = select(3, 2, perf > 0.5);

    let q = vec2<f32>(
        silky_fbm(p + vec2<f32>(time * 0.31, -time * 0.23), oct),
        silky_fbm(p + vec2<f32>(5.2 - time * 0.25, 1.3 + time * 0.29), oct)
    );
    let warp = (2.15 + max(bass, 0.0) * 1.05) * clamp(warp_in, 0.25, 1.90);
    let r = vec2<f32>(
        silky_fbm(p + warp * q + vec2<f32>(1.7 + time * 0.19, 9.2), oct),
        silky_fbm(p + warp * q + vec2<f32>(8.3, 2.8 - time * 0.17), oct)
    );
    let f = silky_fbm(p + (2.05 * clamp(warp_in, 0.55, 1.45)) * r, oct + 1);

    let pool = smoothstep(0.16, 0.76, f);
    let d_ridge = f - 0.52;
    let ridge = exp(-d_ridge * d_ridge * 18.0);
    let pocket = smoothstep(0.12, 0.72, r.x * r.y * 1.85);

    var col = mix(u.c_deep.rgb, u.c_primary.rgb, pool);
    col = mix(col, u.c_secondary.rgb, pocket * 0.78);
    col = mix(col, u.c_tertiary.rgb, ridge * 0.62);

    let lum = dot(col, vec3<f32>(0.2126, 0.7152, 0.0722));
    col = clamp(mix(vec3<f32>(lum), col, clamp(sat, 0.0, 1.75)), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(col, 1.0);
}
"#;

pub const DIFFUSE_SPICY_WGSL: &str = r#"
struct DiffuseSpicyUniforms {
    v0: vec4<f32>,
    v1: vec4<f32>,
    v2: vec4<f32>,
    c_primary: vec4<f32>,
    c_secondary: vec4<f32>,
    c_tertiary: vec4<f32>,
    c_deep: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: DiffuseSpicyUniforms;
@group(0) @binding(1)
var cover_tex: texture_2d<f32>;
@group(0) @binding(2)
var cover_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn rot2(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

fn liquid_warp(p: vec2<f32>, t: f32, strength: f32) -> vec2<f32> {
    let w1 = vec2<f32>(
        sin(p.y * 2.35 + t * 0.27 + cos(p.x * 1.65 - t * 0.19)),
        cos(p.x * 2.20 - t * 0.23 + sin(p.y * 1.75 + t * 0.21))
    );
    let p2 = p + w1 * (0.14 * strength);
    let w2 = vec2<f32>(
        cos(p2.y * 1.85 - p2.x * 1.30 + t * 0.17),
        sin(p2.x * 1.95 + p2.y * 1.25 - t * 0.20)
    );
    return p + (w1 * 0.62 + w2 * 0.38) * (0.19 * strength);
}

fn liquid_warp_fast(p: vec2<f32>, t: f32, strength: f32) -> vec2<f32> {
    let w1 = vec2<f32>(
        sin(p.y * 2.35 + t * 0.27 + cos(p.x * 1.65 - t * 0.19)),
        cos(p.x * 2.20 - t * 0.23 + sin(p.y * 1.75 + t * 0.21))
    );
    return p + w1 * (0.17 * strength);
}

fn smooth_cover_uv(uv: vec2<f32>) -> vec2<f32> {
    // C-infinity periodic mirror into [0.06, 0.94]: eliminates ClampToEdge streaks
    // and MirrorRepeat C1 derivative creases, while avoiding album outer border frames.
    return vec2<f32>(0.5, 0.5) - vec2<f32>(0.44, 0.44) * cos(uv * 3.14159265);
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let time_in = u.v0.x;
    let scale = u.v0.y;
    let bass = u.v0.z;
    let rms = u.v0.w;
    let bounce = u.v1.x;
    let has_cover = u.v1.y;
    let brightness = u.v1.z;
    let sat = u.v1.w;
    let warp_in = u.v2.x;
    let aspect = max(u.v2.y, 0.25);
    let perf = u.v2.z;

    var uv = in.uv;
    let beat_bounce = max(bounce, 0.0);
    let beat_kick = max(bass, 0.0);
    let zoom = 1.0 + beat_bounce * 0.095 + beat_kick * 0.060;
    uv = (uv - 0.5) / zoom + 0.5;
    uv.y = uv.y - bounce * 0.024;

    let scale_norm = clamp((scale - 0.95) / 2.85, 0.0, 1.0);
    let layer_zoom = mix(0.36, 0.92, scale_norm);
    let warp_amt = clamp(warp_in, 0.25, 1.90);
    let orbit_mul = mix(0.45, 1.75, (warp_amt - 0.25) / 1.65);

    let centered = vec2<f32>((uv.x - 0.5) * aspect, uv.y - 0.5);
    let t = time_in * 0.58;
    let pulse = 1.0 + beat_kick * 0.18 + beat_bounce * 0.12;
    let flow_strength = mix(0.45, 1.35, (warp_amt - 0.25) / 1.65) * (1.0 + beat_kick * 0.22);
    let swirl_a = sin(centered.y * 2.4 + t * 0.24) * (warp_amt - 0.25) * (0.045 + beat_kick * 0.055);
    let p_rot = rot2(centered, swirl_a);
    var p: vec2<f32>;
    if (perf > 0.5) {
        p = liquid_warp_fast(p_rot, t, flow_strength);
    } else {
        p = liquid_warp(p_rot, t, flow_strength);
    }

    var cov = vec3<f32>(0.0);
    if (has_cover > 0.001) {
        let uv1 = rot2(p * (layer_zoom * 0.92) / pulse, t * (0.095 * orbit_mul)) + 0.5;
        if (perf > 0.5) {
            let p_mid = liquid_warp_fast(p_rot * 0.92 + vec2<f32>(0.15, -0.12), -t * 0.85 + 1.7, flow_strength * 0.88);
            let uv2 = rot2((p_mid - vec2<f32>(0.18, -0.14) * orbit_mul) * (layer_zoom * 0.76), -t * (0.075 * orbit_mul))
                + 0.5 + vec2<f32>(0.12 * orbit_mul * sin(t * 0.15), 0.10 * orbit_mul * cos(t * 0.12));

            let tc1 = textureSampleLevel(cover_tex, cover_samp, smooth_cover_uv(uv1), 0.0).rgb;
            let tc2 = textureSampleLevel(cover_tex, cover_samp, smooth_cover_uv(uv2), 0.0).rgb;
            cov = tc1 * 0.57 + tc2 * 0.43;
        } else {
            let p_mid = liquid_warp(p_rot * 0.92 + vec2<f32>(0.15, -0.12), -t * 0.85 + 1.7, flow_strength * 0.88);
            let p_far = liquid_warp(p_rot * 0.86 + vec2<f32>(-0.14, 0.16), t * 0.72 + 3.4, flow_strength * 0.78);
            let uv2 = rot2((p_mid - vec2<f32>(0.18, -0.14) * orbit_mul) * (layer_zoom * 0.76), -t * (0.075 * orbit_mul))
                + 0.5 + vec2<f32>(0.12 * orbit_mul * sin(t * 0.15), 0.10 * orbit_mul * cos(t * 0.12));
            let uv3 = rot2((p_far + vec2<f32>(-0.16, 0.16) * orbit_mul) * (layer_zoom * 0.62), t * (0.058 * orbit_mul) + 1.1)
                + 0.5 + vec2<f32>(-0.10 * orbit_mul * cos(t * 0.13), 0.12 * orbit_mul * sin(t * 0.16));

            let tc1 = textureSampleLevel(cover_tex, cover_samp, smooth_cover_uv(uv1), 0.0).rgb;
            let tc2 = textureSampleLevel(cover_tex, cover_samp, smooth_cover_uv(uv2), 0.0).rgb;
            let tc3 = textureSampleLevel(cover_tex, cover_samp, smooth_cover_uv(uv3), 0.0).rgb;
            cov = tc1 * 0.44 + tc2 * 0.33 + tc3 * 0.23;
        }
        cov = mix(cov, cov * cov * (3.0 - 2.0 * cov), 0.45);
    }

    let spread_k = 1.65 / (pulse * (1.0 + beat_kick * 0.32));
    let o1 = vec2<f32>(-0.34 * aspect + 0.16 * orbit_mul * sin(t * 0.32), -0.25 + 0.14 * orbit_mul * cos(t * 0.23));
    let o2 = vec2<f32>( 0.32 * aspect + 0.18 * orbit_mul * cos(t * 0.27), -0.20 + 0.15 * orbit_mul * sin(t * 0.29));
    let o3 = vec2<f32>( 0.28 * aspect + 0.16 * orbit_mul * sin(t * 0.20 + 1.5), 0.28 + 0.14 * orbit_mul * cos(t * 0.25));
    let o4 = vec2<f32>(-0.30 * aspect + 0.14 * orbit_mul * cos(t * 0.22 + 2.2), 0.30 + 0.12 * orbit_mul * sin(t * 0.18));

    let d1 = p - o1;
    let d2 = p - o2;
    let d3 = p - o3;
    let d4 = p - o4;
    let w1 = exp(-dot(d1, d1) * spread_k);
    let w2 = exp(-dot(d2, d2) * (spread_k * 0.92));
    let w3 = exp(-dot(d3, d3) * spread_k);
    let w4 = exp(-dot(d4, d4) * (spread_k * 1.15));
    let wsum = max(w1 + w2 + w3 + w4, 0.001);

    var aurora = (u.c_tertiary.rgb * w1 + u.c_primary.rgb * w2 + u.c_secondary.rgb * w3 + (u.c_deep.rgb * 0.65) * w4) / wsum;
    aurora = aurora + u.c_primary.rgb * (w2 * 0.18 * (0.5 + beat_kick));
    aurora = aurora + u.c_secondary.rgb * (w3 * 0.14 * (0.5 + max(rms, 0.0)));

    var col = mix(aurora, mix(cov, aurora, 0.24), has_cover);
    let lum = dot(col, vec3<f32>(0.2126, 0.7152, 0.0722));
    col = clamp(mix(vec3<f32>(lum), col, clamp(1.38 * sat, 0.0, 2.35)), vec3<f32>(0.0), vec3<f32>(1.0));
    col = mix(u.c_deep.rgb * 0.26, col, 0.94);

    let bright_k = clamp(brightness, 0.35, 1.55);
    let l_post = dot(col, vec3<f32>(0.2126, 0.7152, 0.0722));
    let ceiling = (0.48 + max(rms, 0.0) * 0.08 + beat_kick * 0.08) * bright_k;
    if (l_post > ceiling) {
        col = col * (ceiling / max(l_post, 0.001));
    }
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
"#;

pub const BG_COMPOSITE_STARFIELD_WGSL: &str = r#"
struct BgCompositeUniforms {
    screen: vec4<f32>,
    shell_px: vec4<f32>,
    audio: vec4<f32>,
    style: vec4<f32>,
    star_ctrl: vec4<f32>,
    star_accent: vec4<f32>,
    glow_primary: vec4<f32>,
    glow_secondary: vec4<f32>,
    glow_tertiary: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: BgCompositeUniforms;
@group(0) @binding(1)
var diffuse_tex: texture_2d<f32>;
@group(0) @binding(2)
var custom_tex: texture_2d<f32>;
@group(0) @binding(3)
var bg_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn hash22(p: vec2<f32>) -> vec2<f32> {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 = p3 + dot(p3, p3.yzx + 33.33);
    return fract((p3.xx + p3.yz) * p3.zy);
}

fn eval_star_layer(uv_in: vec2<f32>, scale: f32, time: f32, seed: f32, accent: vec3<f32>, rms: f32) -> vec3<f32> {
    let p = uv_in * scale;
    let id = floor(p);
    let f = fract(p);
    var acc = vec3<f32>(0.0);

    for (var j = -1; j <= 1; j = j + 1) {
        for (var i = -1; i <= 1; i = i + 1) {
            let off = vec2<f32>(f32(i), f32(j));
            let cid = id + off;
            let h = hash22(cid + vec2<f32>(seed * 17.3, seed * 31.7));
            if (h.x > 0.26) {
                continue;
            }
            let h2 = hash22(cid * 1.37 + vec2<f32>(seed * 7.1, 13.9));
            let star_pos = off + vec2<f32>(0.18, 0.18) + h2 * 0.64;
            let d = length(f - star_pos);
            let twinkle = 0.58 + 0.42 * sin(time * (1.2 + h.y * 2.4) + h.x * 41.0);
            let r = (0.045 + h2.x * 0.05) * (1.0 + rms * 0.25);
            let core = 1.0 - smoothstep(0.0, r, d);
            let halo = exp(-d * d * 38.0) * (0.16 + rms * 0.22);
            let star_col = mix(vec3<f32>(0.84, 0.88, 0.99), accent, step(0.55, h.y) * 0.62);
            acc = acc + star_col * (core * 0.85 + halo) * twinkle;
        }
    }
    return acc;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let frag_px = in.pos.xy;
    let shell_min = u.shell_px.xy;
    let shell_max = u.shell_px.zw;
    let shell_sz = max(shell_max - shell_min, vec2<f32>(1.0));
    let half_px = shell_sz * 0.5;
    let uv = (frag_px - shell_min) / shell_sz;

    let mode_id = u32(u.screen.z + 0.5);
    let bass = u.audio.y;
    let rms = u.audio.z;
    let bounce = u.audio.w;
    let fluted = u.style.x;
    let brightness = clamp(u.style.y, 0.35, 1.55);
    let vignette = clamp(u.style.z, 0.0, 0.85);
    let custom_dim = clamp(u.style.w, 0.10, 0.92);

    let bg_base = vec3<f32>(7.0 / 255.0, 7.0 / 255.0, 13.0 / 255.0);
    var col = bg_base;

    if (mode_id == 1u) {
        // LibraryGlow analytical matching build_library_ambient_glow (top 58%) + Live Beats pulse
        if (uv.y <= 0.58 && uv.y >= 0.0 && uv.x >= 0.0 && uv.x <= 1.0) {
            let v = uv.y / 0.58;
            let p1 = u.glow_primary.rgb;
            let p2 = u.glow_secondary.rgb;
            let p3 = u.glow_tertiary.rgb;
            let c1 = max(p1.x, max(p1.y, p1.z)) - min(p1.x, min(p1.y, p1.z));
            let c2 = max(p2.x, max(p2.y, p2.z)) - min(p2.x, min(p2.y, p2.z));
            let c3 = max(p3.x, max(p3.y, p3.z)) - min(p3.x, min(p3.y, p3.z));
            let max_chroma = max(c1, max(c2, c3));
            var left_glow = vec3<f32>(0.30, 0.16, 0.72);
            var right_glow = vec3<f32>(0.10, 0.28, 0.76);
            if (max_chroma >= 0.08) {
                left_glow = clamp(p1 * vec3<f32>(0.85, 0.72, 0.95), vec3<f32>(0.10, 0.06, 0.18), vec3<f32>(0.60, 0.44, 0.72));
                right_glow = clamp(p2 * vec3<f32>(0.70, 0.80, 0.98), vec3<f32>(0.06, 0.08, 0.20), vec3<f32>(0.48, 0.50, 0.74));
            }
            let beat_k = max(bass, 0.0);
            let beat_r = max(rms, 0.0);
            let beat_b = max(bounce, 0.0);
            let beat_spread = 1.0 + beat_k * 0.26 + beat_b * 0.18;
            let beat_gain = 1.0 + beat_k * 0.78 + beat_r * 0.28 + beat_b * 0.36;
            let d_l = (uv.x - 0.18) * (uv.x - 0.18) * 1.4 + (v + 0.05) * (v + 0.05) * 2.2;
            let d_r = (uv.x - 0.82) * (uv.x - 0.82) * 1.4 + (v + 0.05) * (v + 0.05) * 2.4;
            let wl = exp((-d_l * 2.4) / beat_spread);
            let wr = exp((-d_r * 2.6) / beat_spread);
            let fade_y = pow(1.0 - v, 1.55);
            let strength = clamp(fade_y * 0.54 * beat_gain, 0.0, 0.88);
            let mix_col = left_glow * wl + right_glow * wr;
            let glow_col = clamp(bg_base + mix_col * strength, vec3<f32>(0.0), vec3<f32>(1.0));
            col = mix(bg_base, glow_col, 225.0 / 255.0);
        }
    } else if (mode_id == 2u || mode_id == 3u) {
        var suv = uv;
        var glass_sheen = 0.0;
        let beat_k = max(bass, 0.0);
        let beat_r = max(rms, 0.0);
        if (fluted > 0.5) {
            let ribs = max(half_px.x * 0.11, 36.0);
            let phase = suv.x * ribs * 6.2831853;
            let shift_x = select(0.016, 0.018, mode_id == 2u) * (1.0 + beat_k * 0.45);
            suv.x = suv.x + sin(phase) * shift_x;
            suv.y = suv.y + cos(phase) * (0.004 * (1.0 + beat_k * 0.35));
            glass_sheen = (pow(max(0.0, cos(phase)), 3.0) * 0.055 - pow(max(0.0, -cos(phase)), 2.0) * 0.025) * (1.0 + beat_k * 0.55);
        }
        let sampled = textureSampleLevel(diffuse_tex, bg_samp, clamp(suv, vec2<f32>(0.001), vec2<f32>(0.999)), 0.0).rgb;
        let duv = suv - 0.5;
        if (mode_id == 2u) {
            let vig = 1.0 - dot(duv, duv) * vignette;
            let bright = (0.74 + beat_k * 0.36 + beat_r * 0.16) * max(vig, 0.26) * brightness;
            col = clamp(sampled * bright + vec3<f32>(glass_sheen), vec3<f32>(0.015), vec3<f32>(0.94));
        } else {
            let vig = 1.0 - dot(duv, duv) * (0.12 + vignette * 1.25);
            let beat_lum = 0.84 + beat_k * 0.38 + beat_r * 0.18;
            col = clamp(sampled * max(vig, 0.18) * beat_lum * brightness + vec3<f32>(glass_sheen), vec3<f32>(0.015), vec3<f32>(0.92));
        }
        let ign = fract(52.9829189 * fract(dot(frag_px, vec2<f32>(0.06711056, 0.00583715))));
        col = clamp(col + (ign - 0.5) * (1.3 / 255.0), vec3<f32>(0.0), vec3<f32>(1.0));
    } else if (mode_id == 4u) {
        let zoom = 1.0 + max(bounce, 0.0) * 0.065 + max(bass, 0.0) * 0.025;
        let hop_y = -bounce * 12.0;
        let inv_zoom = clamp(1.0 / zoom, 0.72, 1.0);
        let uv_pad = (1.0 - inv_zoom) * 0.5;
        let uv_shift_y = clamp(hop_y / max(shell_sz.y, 180.0), -uv_pad, uv_pad);
        let min_uv = vec2<f32>(uv_pad, clamp(uv_pad - uv_shift_y, 0.0, 0.45));
        let max_uv = vec2<f32>(1.0 - uv_pad, clamp(1.0 - uv_pad - uv_shift_y, 0.55, 1.0));
        let cuv = mix(min_uv, max_uv, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)));
        let base_v = clamp((1.0 - custom_dim) + max(bass, 0.0) * 0.28 + max(rms, 0.0) * 0.10, 0.10, 1.0);
        col = textureSampleLevel(custom_tex, bg_samp, cuv, 0.0).rgb * base_v;
    }

    // Procedural GPU 3D parallax starfield behind transparent UI chrome
    if (u.star_ctrl.x > 0.5 && u.star_ctrl.y > 0.01) {
        let aspect = shell_sz.x / max(shell_sz.y, 1.0);
        let star_t = u.star_accent.w;
        let star_int = clamp(u.star_ctrl.y, 0.0, 1.5);
        let ptr_off = (u.star_ctrl.zw - 0.5) * vec2<f32>(aspect, 1.0);
        var stars = vec3<f32>(0.0);
        for (var l = 0; l < 4; l = l + 1) {
            let depth = fract(f32(l) * 0.25 + star_t * 0.035);
            let fade = smoothstep(0.0, 0.22, depth) * (1.0 - smoothstep(0.82, 1.0, depth));
            let l_scale = mix(11.0, 3.2, depth);
            let p_uv = (uv - 0.5) * vec2<f32>(aspect, 1.0) - ptr_off * (depth * 0.045) + vec2<f32>(0.0, star_t * 0.008 * (1.0 + depth));
            stars = stars + eval_star_layer(p_uv, l_scale, star_t, f32(l) + 1.0, u.star_accent.rgb, rms) * fade * (0.35 + depth * 0.65);
        }
        col = clamp(col + stars * (0.42 * star_int), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(col, 1.0);
}
"#;

pub const KARAOKE_BLUR_WGSL: &str = r#"
struct KaraokeBlurUniforms {
    params: vec4<f32>,
    dest_info: vec4<f32>,
    vp_px: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: KaraokeBlurUniforms;
@group(0) @binding(1)
var src_tex: texture_2d<f32>;
@group(0) @binding(2)
var src_samp: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let dir = u.params.xy;
    let radius = clamp(u.params.z, 0.0, 36.0);
    let intensity = clamp(u.params.w, 0.0, 2.0);
    let texel = 1.0 / max(u.dest_info.xy, vec2<f32>(1.0));
    let step_uv = dir * texel * radius * 0.24;

    // 13-tap normalized Gaussian kernel (sum = 1.0000)
    var w: array<f32, 7>;
    w[0] = 0.1538;
    w[1] = 0.1429;
    w[2] = 0.1146;
    w[3] = 0.0793;
    w[4] = 0.0473;
    w[5] = 0.0244;
    w[6] = 0.0146;

    var acc = textureSampleLevel(src_tex, src_samp, in.uv, 0.0) * w[0];
    for (var i = 1; i < 7; i = i + 1) {
        let d = step_uv * f32(i);
        acc = acc + textureSampleLevel(src_tex, src_samp, clamp(in.uv + d, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0) * w[i];
        acc = acc + textureSampleLevel(src_tex, src_samp, clamp(in.uv - d, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0) * w[i];
    }

    var edge_mask = 1.0;
    if (u.dest_info.w > 0.5) {
        let vp_h = max(u.vp_px.w - u.vp_px.y, 1.0);
        let rel_y = clamp((in.pos.y - u.vp_px.y) / vp_h, 0.0, 1.0);
        let top_fade = smoothstep(0.0, 0.13, rel_y);
        let bot_fade = 1.0 - smoothstep(0.83, 1.0, rel_y);
        edge_mask = top_fade * bot_fade;
    }

    return clamp(acc * (intensity * edge_mask), vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

pub const UI_BLIT_WGSL: &str = r#"
struct UiBlitUniforms {
    stage_uv: vec4<f32>,
    vel_uv: vec4<f32>,
};

@group(0) @binding(0)
var ui_tex: texture_2d<f32>;
@group(0) @binding(1)
var ui_samp: sampler;
@group(0) @binding(2)
var<uniform> u: UiBlitUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let x = select(-1.0, 3.0, vid == 1u);
    let y = select(-1.0, 3.0, vid == 2u);
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    if (u.vel_uv.z > 0.5
        && uv.x >= u.stage_uv.x && uv.x <= u.stage_uv.z
        && uv.y >= u.stage_uv.y && uv.y <= u.stage_uv.w)
    {
        let v = u.vel_uv.xy;
        let c0 = textureSampleLevel(ui_tex, ui_samp, clamp(uv - v * 1.00, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c1 = textureSampleLevel(ui_tex, ui_samp, clamp(uv - v * 0.75, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c2 = textureSampleLevel(ui_tex, ui_samp, clamp(uv - v * 0.50, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c3 = textureSampleLevel(ui_tex, ui_samp, clamp(uv - v * 0.25, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c4 = textureSampleLevel(ui_tex, ui_samp, uv, 0.0);
        let c5 = textureSampleLevel(ui_tex, ui_samp, clamp(uv + v * 0.25, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c6 = textureSampleLevel(ui_tex, ui_samp, clamp(uv + v * 0.50, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c7 = textureSampleLevel(ui_tex, ui_samp, clamp(uv + v * 0.75, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        let c8 = textureSampleLevel(ui_tex, ui_samp, clamp(uv + v * 1.00, u.stage_uv.xy, u.stage_uv.zw), 0.0);
        return c4 * 0.20 + (c3 + c5) * 0.16 + (c2 + c6) * 0.12 + (c1 + c7) * 0.08 + (c0 + c8) * 0.04;
    }
    return textureSampleLevel(ui_tex, ui_samp, uv, 0.0);
}
"#;

pub const COVER_BORDER_WGSL: &str = r#"
struct CoverBorderUniforms {
    screen_outer: vec4<f32>,
    outer_br: vec4<f32>,
    inner_rect: vec4<f32>,
    anim: vec4<f32>,
    c_primary: vec4<f32>,
    c_secondary: vec4<f32>,
    c_tertiary: vec4<f32>,
    c_accent: vec4<f32>,
};

@group(0) @binding(0)
var<uniform> u: CoverBorderUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) dp_pos: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(u.screen_outer.z, u.screen_outer.w),
        vec2<f32>(u.outer_br.x, u.screen_outer.w),
        vec2<f32>(u.screen_outer.z, u.outer_br.y),
        vec2<f32>(u.outer_br.x, u.outer_br.y),
    );
    let p_dp = corners[vid];
    let ndc = vec2<f32>(
        (p_dp.x / max(u.screen_outer.x, 1.0)) * 2.0 - 1.0,
        1.0 - (p_dp.y / max(u.screen_outer.y, 1.0)) * 2.0
    );
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.dp_pos = p_dp;
    return out;
}

fn sdRoundedBox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let inner_min = u.inner_rect.xy;
    let inner_max = u.inner_rect.zw;
    let center = 0.5 * (inner_min + inner_max);
    let half_sz = max(0.5 * (inner_max - inner_min), vec2<f32>(4.0));
    let r = clamp(u.anim.x, 2.0, min(half_sz.x, half_sz.y) * 0.45);
    let time = u.anim.y;
    let bass = clamp(u.anim.z, 0.0, 1.5);
    let bloom = clamp(u.anim.w, 0.0, 1.5);
    let aa_px = 1.0 / max(u.outer_br.z, 1.0);

    let p = in.dp_pos - center;
    let dist = sdRoundedBox(p, half_sz, r);

    let ang = atan2(p.y, p.x);
    let perim_u = fract(ang / 6.2831853 + 0.25);
    let phase = fract(time * 0.28);
    let uu = fract(perim_u + phase);
    let scaled = uu * 4.0;
    let idx0 = u32(floor(scaled)) % 4u;
    let idx1 = (idx0 + 1u) % 4u;
    let f = fract(scaled);

    var stops = array<vec3<f32>, 4>(
        clamp(u.c_primary.rgb, vec3<f32>(0.14), vec3<f32>(1.0)),
        u.c_accent.rgb,
        clamp(u.c_secondary.rgb, vec3<f32>(0.14), vec3<f32>(1.0)),
        clamp(u.c_tertiary.rgb, vec3<f32>(0.14), vec3<f32>(1.0))
    );
    let base_c = mix(stops[idx0], stops[idx1], f);
    let spec = pow(0.5 + 0.5 * cos((perim_u - phase) * 6.2831853), 6.0);

    let core_half_w = (1.8 + bass * 0.85) * 0.5;
    let halo_half_w = core_half_w * 2.4;

    let ad = abs(dist);
    let core_cov = 1.0 - smoothstep(core_half_w - 0.5 * aa_px, core_half_w + 0.7 * aa_px, ad);
    let halo_cov = 1.0 - smoothstep(0.0, halo_half_w + aa_px, ad);

    let core_alpha = core_cov * (235.0 / 255.0);
    let halo_alpha = halo_cov * (min(52.0 + bass * 58.0, 138.0) / 255.0);

    let col_halo = mix(base_c, vec3<f32>(1.0), spec * 0.14);
    let col_core = mix(base_c, vec3<f32>(1.0), spec * 0.28);

    var out_rgb = vec3<f32>(0.0);
    var out_a = 0.0;

    if (bloom > 0.015 && dist > -core_half_w) {
        let pulse = sin(time * 1.4) * 0.5 + 0.5;
        let glow_c = mix(stops[0], stops[1], pulse);
        let spread = 3.5 + bass * 4.5;
        let d_out = max(dist, 0.0) / spread;
        let bglow = exp(-d_out * d_out * 1.45) * bloom * (0.15 + bass * 0.22);
        out_rgb = out_rgb + glow_c * bglow;
        out_a = max(out_a, bglow);
    }

    // Premultiplied Over compositing of halo + crisp core
    out_rgb = out_rgb * (1.0 - halo_alpha) + col_halo * halo_alpha;
    out_a = out_a * (1.0 - halo_alpha) + halo_alpha;

    out_rgb = out_rgb * (1.0 - core_alpha) + col_core * core_alpha;
    out_a = out_a * (1.0 - core_alpha) + core_alpha;

    return vec4<f32>(clamp(out_rgb, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(out_a, 0.0, 1.0));
}
"#;

pub const VISUALIZER_WGSL: &str = r#"
struct VisualizerUniforms {
    screen_bar: vec4<f32>,
    bar_br: vec4<f32>,
    mode: vec4<f32>,
    opts: vec4<f32>,
    timing: vec4<f32>,
    accent_rgba: vec4<f32>,
    unplayed_rgba: vec4<f32>,
    bands: array<vec4<f32>, 8>,
};

@group(0) @binding(0)
var<uniform> u: VisualizerUniforms;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) dp_pos: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    let pad = u.bar_br.z;
    let l = u.screen_bar.z - pad;
    let t = u.screen_bar.w - pad;
    let r = u.bar_br.x + pad;
    let b = u.bar_br.y + pad;
    var corners = array<vec2<f32>, 4>(
        vec2<f32>(l, t),
        vec2<f32>(r, t),
        vec2<f32>(l, b),
        vec2<f32>(r, b),
    );
    let p_dp = corners[vid];
    let ndc = vec2<f32>(
        (p_dp.x / max(u.screen_bar.x, 1.0)) * 2.0 - 1.0,
        1.0 - (p_dp.y / max(u.screen_bar.y, 1.0)) * 2.0
    );
    var out: VsOut;
    out.pos = vec4<f32>(ndc, 0.0, 1.0);
    out.dp_pos = p_dp;
    return out;
}

fn get_band(idx: i32) -> f32 {
    let cu = u32(clamp(idx, 0, 31));
    let v = u.bands[cu >> 2u];
    let lane = cu & 3u;
    if (lane == 0u) { return v.x; }
    if (lane == 1u) { return v.y; }
    if (lane == 2u) { return v.z; }
    return v.w;
}

fn sample_spectrum_smooth(u_pos: f32, sens_in: f32) -> f32 {
    let mirrored = clamp(1.0 - abs(u_pos * 2.0 - 1.0), 0.0, 1.0);
    let band_pos = clamp((1.0 - pow(mirrored, 0.85)) * 31.0, 0.0, 31.0);
    let b1 = i32(floor(band_pos));
    let bf = band_pos - f32(b1);
    let p0 = get_band(b1 - 1);
    let p1 = get_band(b1);
    let p2 = get_band(b1 + 1);
    let p3 = get_band(b1 + 2);
    let bf2 = bf * bf;
    let bf3 = bf2 * bf;
    let spec_val = max(
        0.5 * ((2.0 * p1)
            + (-p0 + p2) * bf
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * bf2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * bf3),
        0.0
    );
    let sens = clamp(sens_in, 0.20, 3.0);
    let scaled = max(spec_val - 0.018, 0.0) * sens;
    return clamp(scaled / (1.0 + scaled * 0.32), 0.0, 1.25);
}

fn solid_raw_amp(u_pos: f32, sens: f32, phase_t: f32, max_extra_h: f32) -> f32 {
    if (u_pos < 0.0 || u_pos > 1.0 || u.timing.w <= 0.002 || max_extra_h <= 0.2) {
        return 0.0;
    }
    let gated = sample_spectrum_smooth(u_pos, sens);
    let edge_taper = pow(max(sin(3.14159265 * clamp(u_pos, 0.0, 1.0)), 0.0), 0.65);
    let wave_travel = 0.78 + 0.14 * sin(u_pos * 15.0 - phase_t * 4.1) + 0.08 * cos(u_pos * 27.0 + phase_t * 2.9);
    return gated * edge_taper * wave_travel * max_extra_h;
}

fn sdRoundedBox(p: vec2<f32>, b: vec2<f32>, r: f32) -> f32 {
    let q = abs(p) - b + vec2<f32>(r, r);
    return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let bar_min = u.screen_bar.zw;
    let bar_max = u.bar_br.xy;
    let bar_w = max(bar_max.x - bar_min.x, 1.0);
    let bar_h = max(bar_max.y - bar_min.y, 1.0);
    let center_y = 0.5 * (bar_min.y + bar_max.y);

    let progress = clamp(u.bar_br.w, 0.0, 1.0);
    let playhead_x = bar_min.x + bar_w * progress;
    let style_id = u32(u.mode.x + 0.5);
    let vis_on = u.mode.y > 0.5;
    let seek_on = u.mode.z > 0.5;
    let vis_h = clamp(u.mode.w, 0.05, 1.5);
    let sens = u.opts.x;
    let line_thick = u.opts.y;
    let hover_t = u.opts.z;
    let show_dot = u.opts.w > 0.5;
    let compact = u.timing.x > 0.5;
    let bloom = clamp(u.timing.y, 0.0, 1.5);
    let phase_t = u.timing.z;
    let max_energy = u.timing.w;

    let accent = u.accent_rgba.rgb;
    let unplayed = u.unplayed_rgba.rgb;

    let x = in.dp_pos.x;
    let y = in.dp_pos.y;
    let dy = y - center_y;
    let u_pos = (x - bar_min.x) / bar_w;
    let in_bar_x = smoothstep(-0.6, 0.4, x - bar_min.x) * smoothstep(-0.6, 0.4, bar_max.x - x);

    let min_hh = line_thick * 0.5;
    let max_extra_h = max(bar_h * 0.45 * vis_h - min_hh, 0.0);

    var out_rgb = vec3<f32>(0.0);
    var out_a = 0.0;

    // Optional soft accent bloom behind played region
    if (bloom > 0.015 && progress > 0.005 && x >= bar_min.x - 16.0 && x <= playhead_x + 16.0) {
        let bx = max(max(bar_min.x - x, 0.0), max(x - playhead_x, 0.0)) / 14.0;
        let bh = max(max_extra_h * 0.65, 3.0);
        let by = max(abs(dy) - bh * 0.35, 0.0) / 14.0;
        let bval = exp(-(bx * bx + by * by) * 1.65) * bloom * (0.20 + hover_t * 0.12);
        out_rgb = accent * bval;
        out_a = bval;
    }

    let play_cov = 1.0 - smoothstep(-0.6, 0.6, x - playhead_x);
    let base_col = mix(unplayed, accent, play_cov);

    if (!vis_on || u.mode.w <= 0.02) {
        let cov = (1.0 - smoothstep(min_hh - 0.1, min_hh + 0.85, abs(dy))) * in_bar_x;
        let c = select(unplayed, base_col, progress > 0.001);
        out_rgb = out_rgb * (1.0 - cov) + c * cov;
        out_a = out_a * (1.0 - cov) + cov;
    } else if (style_id == 0u) {
        // SolidWave with 5-tap Gaussian smoothing
        let step_u = 1.0 / clamp(round(bar_w / 2.4), 88.0, 320.0);
        let h_s = solid_raw_amp(u_pos - step_u * 2.0, sens, phase_t, max_extra_h) * 0.09
                + solid_raw_amp(u_pos - step_u, sens, phase_t, max_extra_h) * 0.24
                + solid_raw_amp(u_pos, sens, phase_t, max_extra_h) * 0.34
                + solid_raw_amp(u_pos + step_u, sens, phase_t, max_extra_h) * 0.24
                + solid_raw_amp(u_pos + step_u * 2.0, sens, phase_t, max_extra_h) * 0.09;
        let hh = min_hh + h_s;
        let cov = (1.0 - smoothstep(hh - 0.1, hh + 0.85, abs(dy))) * in_bar_x;
        out_rgb = out_rgb * (1.0 - cov) + base_col * cov;
        out_a = out_a * (1.0 - cov) + cov;
    } else if (style_id == 1u) {
        // MirroredBars
        if (x >= bar_min.x - 2.0 && x <= bar_max.x + 2.0) {
            let pitch = select(5.0, 4.2, compact);
            let n_bars = clamp(floor(bar_w / pitch), 28.0, 180.0);
            let step_w = bar_w / n_bars;
            let bar_idx = clamp(floor((x - bar_min.x) / step_w), 0.0, n_bars - 1.0);
            let bu = (bar_idx + 0.5) / n_bars;
            let bx = bar_min.x + bu * bar_w;
            var amp = 0.0;
            if (max_energy > 0.002) {
                let s = sample_spectrum_smooth(bu, sens);
                let ripple = 0.86 + 0.14 * sin(bu * 31.0 - phase_t * 5.0);
                amp = s * ripple * max_extra_h;
            }
            let hh = max(min_hh + amp, min_hh);
            let bar_thick = clamp(step_w * 0.56, 1.6, 3.2);
            let sd = sdRoundedBox(vec2<f32>(x - bx, dy), vec2<f32>(bar_thick * 0.5, hh), min(2.0, bar_thick * 0.5));
            let cov = 1.0 - smoothstep(-0.45, 0.65, sd);
            let col = select(unplayed, accent, bx <= playhead_x);
            out_rgb = out_rgb * (1.0 - cov) + col * cov;
            out_a = out_a * (1.0 - cov) + cov;
        }
    } else if (style_id == 2u) {
        // TwinRibbon
        if (x >= bar_min.x - 1.0 && x <= bar_max.x + 1.0) {
            let du = 1.5 / bar_w;
            var env0 = 0.0;
            var env1 = 0.0;
            if (max_energy > 0.002) {
                let taper0 = pow(max(sin(3.14159265 * clamp(u_pos, 0.0, 1.0)), 0.0), 0.6);
                let taper1 = pow(max(sin(3.14159265 * clamp(u_pos + du, 0.0, 1.0)), 0.0), 0.6);
                env0 = sample_spectrum_smooth(clamp(u_pos, 0.0, 1.0), sens) * taper0 * max_extra_h;
                env1 = sample_spectrum_smooth(clamp(u_pos + du, 0.0, 1.0), sens) * taper1 * max_extra_h;
            }
            let y_up0 = -env0 * (0.45 + 0.55 * sin(u_pos * 20.0 - phase_t * 4.8));
            let y_up1 = -env1 * (0.45 + 0.55 * sin((u_pos + du) * 20.0 - phase_t * 4.8));
            let y_lo0 =  env0 * (0.45 + 0.55 * cos(u_pos * 26.0 + phase_t * 3.9));
            let y_lo1 =  env1 * (0.45 + 0.55 * cos((u_pos + du) * 26.0 + phase_t * 3.9));

            let slope_up = (y_up1 - y_up0) / 1.5;
            let slope_lo = (y_lo1 - y_lo0) / 1.5;
            let d_up = abs(dy - y_up0) / sqrt(1.0 + slope_up * slope_up);
            let d_lo = abs(dy - y_lo0) / sqrt(1.0 + slope_lo * slope_lo);

            let is_played = x <= playhead_x;
            let thick_up = select(1.7, 1.85, is_played) * 0.5;
            let thick_lo = select(1.3, 1.4, is_played) * 0.5;
            let a_lo = (1.0 - smoothstep(thick_lo - 0.15, thick_lo + 0.85, d_lo)) * in_bar_x * select(145.0 / 255.0, 168.0 / 255.0, is_played);
            let a_up = (1.0 - smoothstep(thick_up - 0.15, thick_up + 0.85, d_up)) * in_bar_x;
            let rc = select(unplayed, accent, is_played);

            out_rgb = out_rgb * (1.0 - a_lo) + rc * a_lo;
            out_a = out_a * (1.0 - a_lo) + a_lo;
            out_rgb = out_rgb * (1.0 - a_up) + rc * a_up;
            out_a = out_a * (1.0 - a_up) + a_up;
        }
    } else {
        // PulseDots
        if (x >= bar_min.x - 3.0 && x <= bar_max.x + 3.0) {
            let spacing = select(6.5, 5.5, compact);
            let n_dots = clamp(floor(bar_w / spacing), 24.0, 150.0);
            let step_w = bar_w / n_dots;
            let idx = clamp(floor((x - bar_min.x) / step_w), 0.0, n_dots - 1.0);
            let du = (idx + 0.5) / n_dots;
            let dx_pos = bar_min.x + du * bar_w;
            var amp = 0.0;
            if (max_energy > 0.002) {
                amp = sample_spectrum_smooth(du, sens) * max_extra_h;
            }
            let r_dot = clamp(1.15 + (amp / max(max_extra_h, 1.0)) * 1.1, 1.1, 2.3);
            let col = select(unplayed, accent, dx_pos <= playhead_x);
            if (amp < 1.1) {
                let d = length(vec2<f32>(x - dx_pos, dy));
                let cov = 1.0 - smoothstep(r_dot - 0.45, r_dot + 0.65, d);
                out_rgb = out_rgb * (1.0 - cov) + col * cov;
                out_a = out_a * (1.0 - cov) + cov;
            } else {
                let wave = abs(sin(du * 18.0 - phase_t * 4.2)) * 0.25 + 0.75;
                let mirror_y = amp * wave;
                let d_top = length(vec2<f32>(x - dx_pos, dy + mirror_y));
                let d_bot = length(vec2<f32>(x - dx_pos, dy - mirror_y));
                let c_top = 1.0 - smoothstep(r_dot - 0.45, r_dot + 0.65, d_top);
                let c_bot = (1.0 - smoothstep(r_dot * 0.85 - 0.45, r_dot * 0.85 + 0.65, d_bot)) * (180.0 / 255.0);
                out_rgb = out_rgb * (1.0 - c_bot) + col * c_bot;
                out_a = out_a * (1.0 - c_bot) + c_bot;
                out_rgb = out_rgb * (1.0 - c_top) + col * c_top;
                out_a = out_a * (1.0 - c_top) + c_top;
            }
        }
    }

    // Playhead Micro-Dot + bloom
    if (seek_on && show_dot) {
        let dot_r = 2.0 + hover_t * 1.15;
        let d_dot = length(vec2<f32>(x - playhead_x, dy));
        if (bloom > 0.015) {
            let db = d_dot / (dot_r * 2.2);
            let bg = exp(-db * db * 1.8) * bloom * (0.28 + hover_t * 0.22);
            out_rgb = out_rgb + accent * bg;
            out_a = max(out_a, bg);
        }
        let dcov = 1.0 - smoothstep(dot_r - 0.45, dot_r + 0.65, d_dot);
        out_rgb = out_rgb * (1.0 - dcov) + vec3<f32>(1.0) * dcov;
        out_a = out_a * (1.0 - dcov) + dcov;
    }

    return vec4<f32>(clamp(out_rgb, vec3<f32>(0.0), vec3<f32>(1.0)), clamp(out_a, 0.0, 1.0));
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_uniform_structs_are_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<DiffuseFluidUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<DiffuseSpicyUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<BgCompositeUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<KaraokeBlurUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<UiBlitUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<CoverBorderUniforms>() % 16, 0);
        assert_eq!(std::mem::size_of::<VisualizerUniforms>() % 16, 0);
    }

    #[test]
    fn wgsl_shaders_have_entry_points() {
        for (name, src) in [
            ("DIFFUSE_FLUID_WGSL", DIFFUSE_FLUID_WGSL),
            ("DIFFUSE_SPICY_WGSL", DIFFUSE_SPICY_WGSL),
            ("BG_COMPOSITE_STARFIELD_WGSL", BG_COMPOSITE_STARFIELD_WGSL),
            ("KARAOKE_BLUR_WGSL", KARAOKE_BLUR_WGSL),
            ("UI_BLIT_WGSL", UI_BLIT_WGSL),
            ("COVER_BORDER_WGSL", COVER_BORDER_WGSL),
            ("VISUALIZER_WGSL", VISUALIZER_WGSL),
        ] {
            assert!(src.contains("fn vs_main"), "{name} missing vs_main");
            assert!(src.contains("fn fs_main"), "{name} missing fs_main");
        }
    }

    fn test_wgpu_adapter() -> Option<wgpu::Adapter> {
        // GitHub Actions macOS Intel VMs expose a paravirtual Metal device where headless
        // texture readback / shader compilation aborts in Metal runtime. Skip GPU-backed
        // wgpu tests on headless macOS CI while keeping static WGSL & layout tests active.
        if cfg!(target_os = "macos") && std::env::var_os("CI").is_some() {
            return None;
        }
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
            }))
        })
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: None,
                force_fallback_adapter: true,
            }))
        })
    }

    #[test]
    fn all_wgsl_shaders_compile_under_wgpu() {
        let Some(adapter) = test_wgpu_adapter() else {
            return;
        };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("shader_validation_test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        )) else {
            return;
        };

        for (name, src) in [
            ("DIFFUSE_FLUID_WGSL", DIFFUSE_FLUID_WGSL),
            ("DIFFUSE_SPICY_WGSL", DIFFUSE_SPICY_WGSL),
            ("BG_COMPOSITE_STARFIELD_WGSL", BG_COMPOSITE_STARFIELD_WGSL),
            ("KARAOKE_BLUR_WGSL", KARAOKE_BLUR_WGSL),
            ("UI_BLIT_WGSL", UI_BLIT_WGSL),
            ("COVER_BORDER_WGSL", COVER_BORDER_WGSL),
            ("VISUALIZER_WGSL", VISUALIZER_WGSL),
        ] {
            device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(name),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let err = pollster::block_on(device.pop_error_scope());
            assert!(err.is_none(), "WGSL validation failed for {name}: {err:?}");
        }
    }

    #[test]
    fn diffuse_fluid_wgsl_renders_smooth_without_step_discontinuities() {
        use wgpu::util::DeviceExt as _;

        let Some(adapter) = test_wgpu_adapter() else {
            return;
        };

        let Ok((device, queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("diffuse_fluid_readback_test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        )) else {
            return;
        };

        let w: u32 = 1280;
        let h: u32 = 720;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("diffuse_fluid_test_rt"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("diffuse_fluid_test_shader"),
            source: wgpu::ShaderSource::Wgsl(DIFFUSE_FLUID_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("diffuse_fluid_test_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("diffuse_fluid_test_pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("diffuse_fluid_test_pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let uniforms = DiffuseFluidUniforms {
            v0: [0.5, 2.92, 0.15, 0.10],
            v1: [0.02, 0.0, 0.95, 1.15],
            v2: [1.05, 1.6, 0.0, 0.0],
            c_primary: [0.55, 0.18, 0.58, 1.0],
            c_secondary: [0.22, 0.28, 0.62, 1.0],
            c_tertiary: [0.85, 0.45, 0.78, 1.0],
            c_deep: [0.10, 0.06, 0.18, 1.0],
        };
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("diffuse_fluid_test_ubuf"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("diffuse_fluid_test_bg"),
            layout: &bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }],
        });

        let bpr = w * 4;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("diffuse_fluid_test_staging"),
            size: (bpr * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("diffuse_fluid_test_enc"),
        });
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("diffuse_fluid_test_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(&pipe);
            rpass.set_bind_group(0, &bg, &[]);
            rpass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(std::iter::once(encoder.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range();

        let px_at = |x: usize, y: usize| -> [u8; 3] {
            let i = (y * w as usize + x) * 4;
            [data[i], data[i + 1], data[i + 2]]
        };
        let mut max_jump: i32 = 0;
        let mut max_pos = (0usize, 0usize, 'h');
        for y in 0..h as usize {
            for x in 0..w as usize {
                let c = px_at(x, y);
                if x + 1 < w as usize {
                    let r = px_at(x + 1, y);
                    let d = (c[0] as i32 - r[0] as i32)
                        .abs()
                        .max((c[1] as i32 - r[1] as i32).abs())
                        .max((c[2] as i32 - r[2] as i32).abs());
                    if d > max_jump {
                        max_jump = d;
                        max_pos = (x, y, 'h');
                    }
                }
                if y + 1 < h as usize {
                    let b = px_at(x, y + 1);
                    let d = (c[0] as i32 - b[0] as i32)
                        .abs()
                        .max((c[1] as i32 - b[1] as i32).abs())
                        .max((c[2] as i32 - b[2] as i32).abs());
                    if d > max_jump {
                        max_jump = d;
                        max_pos = (x, y, 'v');
                    }
                }
            }
        }
        let (mx, my, _dir) = max_pos;
        assert!(
            max_jump <= 8,
            "DIFFUSE_FLUID_WGSL produced a step discontinuity: max_jump={max_jump} at ({mx},{my})"
        );
    }

    #[test]
    fn diffuse_spicy_wgsl_renders_smooth_without_seams_or_stripes() {
        use wgpu::util::DeviceExt as _;

        let Some(adapter) = test_wgpu_adapter() else {
            return;
        };

        let Ok((device, queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("diffuse_spicy_readback_test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        )) else {
            return;
        };

        let w: u32 = 1280;
        let h: u32 = 720;
        let rt = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("diffuse_spicy_test_rt"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let rt_view = rt.create_view(&wgpu::TextureViewDescriptor::default());

        // Worst-case torture-test cover: razor-sharp split + bright white border along all 4 edges,
        // pre-blurred to 64x64 with the exact real DiffuseEngine pre-blur pipeline.
        let src_sz: usize = 128;
        let mut raw_rgba = vec![0_u8; src_sz * src_sz * 4];
        for y in 0..src_sz {
            for x in 0..src_sz {
                let idx = (y * src_sz + x) * 4;
                let on_border = x < 4 || x >= src_sz - 4 || y < 4 || y >= src_sz - 4;
                let rgb = if on_border {
                    [255_u8, 255, 255]
                } else if x < src_sz / 2 {
                    [240, 30, 120]
                } else {
                    [15, 195, 245]
                };
                raw_rgba[idx] = rgb[0];
                raw_rgba[idx + 1] = rgb[1];
                raw_rgba[idx + 2] = rgb[2];
                raw_rgba[idx + 3] = 255;
            }
        }
        let cov_rgba = crate::ui::diffuse::downsample_and_blur_cover(src_sz, src_sz, &raw_rgba, 64);
        let cov_sz: u32 = 64;
        let cov_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("diffuse_spicy_torture_cover"),
            size: wgpu::Extent3d {
                width: cov_sz,
                height: cov_sz,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &cov_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &cov_rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(cov_sz * 4),
                rows_per_image: Some(cov_sz),
            },
            wgpu::Extent3d {
                width: cov_sz,
                height: cov_sz,
                depth_or_array_layers: 1,
            },
        );
        let cov_view = cov_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let mirror_samp = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("diffuse_spicy_test_mirror"),
            address_mode_u: wgpu::AddressMode::MirrorRepeat,
            address_mode_v: wgpu::AddressMode::MirrorRepeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("diffuse_spicy_seam_shader"),
            source: wgpu::ShaderSource::Wgsl(DIFFUSE_SPICY_WGSL.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("diffuse_spicy_seam_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("diffuse_spicy_seam_pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("diffuse_spicy_seam_pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        // High scale (3.8) + widescreen aspect (1.78) + min warp (0.25) forces UV far outside [0, 1]
        let uniforms = DiffuseSpicyUniforms {
            v0: [3.7, 3.8, 0.35, 0.25],
            v1: [0.12, 1.0, 1.0, 1.15],
            v2: [0.25, 16.0 / 9.0, 0.0, 0.0],
            c_primary: [0.90, 0.16, 0.52, 1.0],
            c_secondary: [0.10, 0.72, 0.94, 1.0],
            c_tertiary: [0.62, 0.32, 0.88, 1.0],
            c_deep: [0.06, 0.05, 0.12, 1.0],
        };
        let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("diffuse_spicy_seam_ubuf"),
            contents: bytemuck::bytes_of(&uniforms),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("diffuse_spicy_seam_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&cov_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&mirror_samp),
                },
            ],
        });

        let bpr = w * 4;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("diffuse_spicy_seam_staging"),
            size: (bpr * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        for perf in [0.0_f32, 1.0_f32] {
            let uniforms = DiffuseSpicyUniforms {
                v0: [3.7, 3.8, 0.35, 0.25],
                v1: [0.12, 1.0, 1.0, 1.15],
                v2: [0.25, 16.0 / 9.0, perf, 0.0],
                c_primary: [0.90, 0.16, 0.52, 1.0],
                c_secondary: [0.10, 0.72, 0.94, 1.0],
                c_tertiary: [0.62, 0.32, 0.88, 1.0],
                c_deep: [0.06, 0.05, 0.12, 1.0],
            };
            queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&uniforms));

            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("diffuse_spicy_seam_enc"),
            });
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("diffuse_spicy_seam_rp"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &rt_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                rp.set_pipeline(&pipe);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &rt,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bpr),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(enc.finish()));

            let slice = staging.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            device.poll(wgpu::Maintain::Wait);
            rx.recv().unwrap().unwrap();
            let data = slice.get_mapped_range();

            let px_at = |x: usize, y: usize| -> [i32; 3] {
                let i = (y * w as usize + x) * 4;
                [data[i] as i32, data[i + 1] as i32, data[i + 2] as i32]
            };
            let mut max_jump = 0i32;
            let mut max_crease = 0i32;
            let mut min_r = 255i32;
            let mut max_r = 0i32;
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let c = px_at(x, y);
                    min_r = min_r.min(c[0]);
                    max_r = max_r.max(c[0]);
                    if x + 1 < w as usize {
                        let r = px_at(x + 1, y);
                        let d = (c[0] - r[0])
                            .abs()
                            .max((c[1] - r[1]).abs())
                            .max((c[2] - r[2]).abs());
                        max_jump = max_jump.max(d);
                    }
                    if y + 1 < h as usize {
                        let b = px_at(x, y + 1);
                        let d = (c[0] - b[0])
                            .abs()
                            .max((c[1] - b[1]).abs())
                            .max((c[2] - b[2]).abs());
                        max_jump = max_jump.max(d);
                    }
                    if x > 0 && x + 1 < w as usize {
                        let l = px_at(x - 1, y);
                        let r = px_at(x + 1, y);
                        let d2 = (l[0] - 2 * c[0] + r[0])
                            .abs()
                            .max((l[1] - 2 * c[1] + r[1]).abs())
                            .max((l[2] - 2 * c[2] + r[2]).abs());
                        max_crease = max_crease.max(d2);
                    }
                    if y > 0 && y + 1 < h as usize {
                        let t = px_at(x, y - 1);
                        let b = px_at(x, y + 1);
                        let d2 = (t[0] - 2 * c[0] + b[0])
                            .abs()
                            .max((t[1] - 2 * c[1] + b[1]).abs())
                            .max((t[2] - 2 * c[2] + b[2]).abs());
                        max_crease = max_crease.max(d2);
                    }
                }
            }
            drop(data);
            staging.unmap();
            assert!(
                max_jump <= 6,
                "DIFFUSE_SPICY_WGSL (perf={perf}) produced a sharp seam/step: max_jump={max_jump}"
            );
            assert!(
                max_crease <= 6,
                "DIFFUSE_SPICY_WGSL (perf={perf}) produced a sharp C1 crease: max_crease={max_crease}"
            );
            assert!(
                max_r - min_r >= 25,
                "DIFFUSE_SPICY_WGSL (perf={perf}) color clouds collapsed too flat: r range [{min_r}, {max_r}]"
            );
        }
    }

    #[test]
    fn live_beats_shaders_compile_and_library_glow_reacts_to_bass() {
        let Some(adapter) = test_wgpu_adapter() else {
            return;
        };

        let Ok((device, queue)) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("live_beats_shader_test"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        )) else {
            return;
        };

        // Ensure all live-beats-touched shaders validate cleanly under wgpu/naga
        let _spicy_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("diffuse_spicy_test"),
            source: wgpu::ShaderSource::Wgsl(DIFFUSE_SPICY_WGSL.into()),
        });
        let _border_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cover_border_test"),
            source: wgpu::ShaderSource::Wgsl(COVER_BORDER_WGSL.into()),
        });
        let bg_sm = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bg_composite_test"),
            source: wgpu::ShaderSource::Wgsl(BG_COMPOSITE_STARFIELD_WGSL.into()),
        });

        let w: u32 = 256;
        let h: u32 = 256;
        let rt = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("lib_glow_rt"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let rt_view = rt.create_view(&wgpu::TextureViewDescriptor::default());
        let dummy = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("dummy_tex"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let dummy_view = dummy.create_view(&wgpu::TextureViewDescriptor::default());
        let samp = device.create_sampler(&wgpu::SamplerDescriptor::default());

        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bg_test_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bg_test_pl"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let pipe = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("bg_test_pipe"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &bg_sm,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &bg_sm,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bg_test_ubuf"),
            size: std::mem::size_of::<BgCompositeUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg_test_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&dummy_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&dummy_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(&samp),
                },
            ],
        });

        let bpr = w * 4;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bg_test_staging"),
            size: (bpr * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let render_mean_luma = |bass: f32, bounce: f32| -> f64 {
            let u = BgCompositeUniforms {
                screen: [w as f32, h as f32, 1.0, 0.0],
                shell_px: [0.0, 0.0, w as f32, h as f32],
                audio: [1.0, bass, bass * 0.6, bounce],
                style: [0.0, 1.0, 0.28, 0.45],
                star_ctrl: [0.0, 0.0, 0.5, 0.5],
                star_accent: [0.5, 0.5, 1.0, 1.0],
                glow_primary: [0.65, 0.25, 0.85, 1.0],
                glow_secondary: [0.20, 0.48, 0.90, 1.0],
                glow_tertiary: [0.40, 0.35, 0.70, 1.0],
            };
            queue.write_buffer(&ubuf, 0, bytemuck::bytes_of(&u));
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bg_test_enc"),
            });
            {
                let mut rp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("bg_test_rp"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &rt_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                rp.set_pipeline(&pipe);
                rp.set_bind_group(0, &bg, &[]);
                rp.draw(0..3, 0..1);
            }
            enc.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &rt,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(bpr),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(enc.finish()));
            let slice = staging.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            device.poll(wgpu::Maintain::Wait);
            rx.recv().unwrap().unwrap();
            let data = slice.get_mapped_range();
            let sum: u64 = (0..((w * (h / 2)) as usize))
                .map(|i| {
                    let p = i * 4;
                    data[p] as u64 + data[p + 1] as u64 + data[p + 2] as u64
                })
                .sum();
            drop(data);
            staging.unmap();
            sum as f64 / ((w * (h / 2)) as f64 * 3.0)
        };

        let quiet_luma = render_mean_luma(0.0, 0.0);
        let beat_luma = render_mean_luma(0.90, 0.65);
        assert!(
            beat_luma > quiet_luma + 5.0,
            "LibraryGlow should brighten visibly on beats: quiet={quiet_luma:.2}, beat={beat_luma:.2}"
        );
    }
}
