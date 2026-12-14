use std::sync::Arc;

use bytemuck::Zeroable;
use egui::epaint::{ClippedPrimitive, Primitive};
use egui::{Rect, TexturesDelta};
use egui_wgpu::ScreenDescriptor;
use wgpu::util::DeviceExt;

use crate::audio::engine::AudioTelemetry;
use crate::audio::spectrum::{SharedSpectrumState, SpectrumSnapshot};
use crate::gpu::scene::{
    BackgroundGpuMode, CoverBorderGpuSlot, GpuSceneFrame, VisualizerGpuSlot,
};
use crate::gpu::shaders::{
    BgCompositeUniforms, CoverBorderUniforms, DiffuseFluidUniforms, DiffuseSpicyUniforms,
    KaraokeBlurUniforms, UiBlitUniforms, VisualizerUniforms, BG_COMPOSITE_STARFIELD_WGSL,
    COVER_BORDER_WGSL, DIFFUSE_FLUID_WGSL, DIFFUSE_SPICY_WGSL, KARAOKE_BLUR_WGSL, UI_BLIT_WGSL,
    VISUALIZER_WGSL,
};
use crate::ui::diffuse::CoverPalette;
use crate::ui::spicy_karaoke::KaraokeBlurMarker;

pub const DIFFUSE_FBO_W: u32 = 640;
pub const DIFFUSE_FBO_H: u32 = 360;
const DIFFUSE_FBO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

const BLEND_PREMUL_OVER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

const BLEND_ADDITIVE_PRESERVE_ALPHA: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

struct KaraokeBlurTargets {
    a: OffscreenTarget,
    b: OffscreenTarget,
    h_bg: wgpu::BindGroup,
    v_bg: wgpu::BindGroup,
}

struct OffscreenTarget {
    _tex: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

impl OffscreenTarget {
    fn new(
        device: &wgpu::Device,
        label: &str,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
        extra_usage: wgpu::TextureUsages,
    ) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | extra_usage,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            _tex: tex,
            view,
            width,
            height,
        }
    }
}

struct UploadedTex {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
    gen_id: u64,
}

impl UploadedTex {
    fn new_dummy(device: &wgpu::Device, queue: &wgpu::Queue, label: &str, rgba: [u8; 4]) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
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
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            tex,
            view,
            width: 1,
            height: 1,
            gen_id: 0,
        }
    }

    fn upload_if_changed(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        label: &str,
        src: Option<&(usize, usize, Arc<Vec<u8>>, u64)>,
    ) -> bool {
        let Some((w, h, bytes, gen_id)) = src else {
            if self.width > 1 || self.height > 1 || self.gen_id != 0 {
                *self = Self::new_dummy(device, queue, label, [0, 0, 0, 0]);
                return true;
            }
            return false;
        };
        if self.gen_id == *gen_id || *w == 0 || *h == 0 || bytes.len() < w * h * 4 {
            return false;
        }
        let w_u32 = *w as u32;
        let h_u32 = *h as u32;
        if self.width != w_u32 || self.height != h_u32 {
            self.tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w_u32,
                    height: h_u32,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.view = self.tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.width = w_u32;
            self.height = h_u32;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes[..(w * h * 4)],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w_u32 * 4),
                rows_per_image: Some(h_u32),
            },
            wgpu::Extent3d {
                width: w_u32,
                height: h_u32,
                depth_or_array_layers: 1,
            },
        );
        self.gen_id = *gen_id;
        true
    }
}

struct SlotBuffer {
    buf: wgpu::Buffer,
    bg: wgpu::BindGroup,
}

enum UiSegment {
    Normal(Vec<ClippedPrimitive>),
    Blur {
        prims: Vec<ClippedPrimitive>,
        viewport_rect: Rect,
        blur_radius_px: f32,
        intensity: f32,
        additive_glow: bool,
    },
}

struct LiveGpuDynamics {
    initialized: bool,
    diffuse_time: f32,
    diffuse_palette: CoverPalette,
    beat: crate::audio::spectrum::BeatReactiveState,
    anim_time: f32,
    starfield_time: f32,
}

impl Default for LiveGpuDynamics {
    fn default() -> Self {
        Self {
            initialized: false,
            diffuse_time: 0.0,
            diffuse_palette: CoverPalette::default(),
            beat: crate::audio::spectrum::BeatReactiveState::default(),
            anim_time: 0.0,
            starfield_time: 0.0,
        }
    }
}

pub struct GpuCompositor {
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
    pixels_per_point: f32,
    has_ui_layer: bool,

    egui_renderer: egui_wgpu::Renderer,

    linear_clamp_sampler: wgpu::Sampler,
    linear_mirror_sampler: wgpu::Sampler,

    diffuse_fbo: OffscreenTarget,
    ui_layer: OffscreenTarget,
    karaoke_blur: Option<KaraokeBlurTargets>,
    capture_target: Option<OffscreenTarget>,

    spicy_cover_tex: UploadedTex,
    custom_bg_tex: UploadedTex,

    diffuse_fluid_pipeline: wgpu::RenderPipeline,
    diffuse_fluid_buf: wgpu::Buffer,
    diffuse_fluid_bg: wgpu::BindGroup,

    diffuse_spicy_pipeline: wgpu::RenderPipeline,
    diffuse_spicy_bgl: wgpu::BindGroupLayout,
    diffuse_spicy_buf: wgpu::Buffer,
    diffuse_spicy_bg: wgpu::BindGroup,

    bg_composite_pipeline: wgpu::RenderPipeline,
    bg_composite_bgl: wgpu::BindGroupLayout,
    bg_composite_buf: wgpu::Buffer,
    bg_composite_bg: wgpu::BindGroup,

    karaoke_blur_bgl: wgpu::BindGroupLayout,
    karaoke_blur_copy_pipeline: wgpu::RenderPipeline,
    karaoke_blur_over_pipeline: wgpu::RenderPipeline,
    karaoke_blur_add_pipeline: wgpu::RenderPipeline,
    karaoke_blur_h_buf: wgpu::Buffer,
    karaoke_blur_v_buf: wgpu::Buffer,

    ui_blit_bgl: wgpu::BindGroupLayout,
    ui_blit_pipeline: wgpu::RenderPipeline,
    ui_blit_buf: wgpu::Buffer,
    ui_blit_bg: wgpu::BindGroup,

    cover_border_bgl: wgpu::BindGroupLayout,
    cover_border_pipeline: wgpu::RenderPipeline,
    cover_border_slots: Vec<SlotBuffer>,

    visualizer_bgl: wgpu::BindGroupLayout,
    visualizer_pipeline: wgpu::RenderPipeline,
    visualizer_slots: Vec<SlotBuffer>,

    latest_scene: GpuSceneFrame,
    live: LiveGpuDynamics,
    live_spectrum: SpectrumSnapshot,
}

impl GpuCompositor {
    pub fn new(
        window: Arc<winit::window::Window>,
        width: u32,
        height: u32,
        pixels_per_point: f32,
    ) -> Result<Self, String> {
        let backends = if cfg!(target_os = "linux") {
            wgpu::Backends::PRIMARY | wgpu::Backends::GL
        } else {
            wgpu::Backends::PRIMARY
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let surface = instance
            .create_surface(window)
            .map_err(|e| format!("Failed to create wgpu surface: {e}"))?;

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .or_else(|| {
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            }))
        })
        .ok_or_else(|| "No suitable GPU adapter found for wgpu surface".to_string())?;

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("void_wgpu_device"),
                required_features: wgpu::Features::empty(),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
            },
            None,
        ))
        .map_err(|e| format!("Failed to request wgpu device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let format = egui_wgpu::preferred_framebuffer_format(&caps.formats)
            .map_err(|e| format!("Surface format selection failed: {e}"))?;
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Fifo) {
            wgpu::PresentMode::Fifo
        } else {
            caps.present_modes[0]
        };
        let alpha_mode = if caps
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::Opaque)
        {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes[0]
        };

        let width = width.max(1);
        let height = height.max(1);
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width,
            height,
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&device, &surface_config);

        let egui_renderer = egui_wgpu::Renderer::new(&device, format, None, 1, true);

        let linear_clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("void_linear_clamp"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let linear_mirror_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("void_linear_mirror"),
            address_mode_u: wgpu::AddressMode::MirrorRepeat,
            address_mode_v: wgpu::AddressMode::MirrorRepeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let diffuse_fbo = OffscreenTarget::new(
            &device,
            "void_diffuse_fbo",
            DIFFUSE_FBO_W,
            DIFFUSE_FBO_H,
            DIFFUSE_FBO_FORMAT,
            wgpu::TextureUsages::empty(),
        );
        let ui_layer = OffscreenTarget::new(
            &device,
            "void_ui_layer",
            width,
            height,
            format,
            wgpu::TextureUsages::empty(),
        );

        let spicy_cover_tex =
            UploadedTex::new_dummy(&device, &queue, "void_spicy_cover", [12, 12, 20, 255]);
        let custom_bg_tex =
            UploadedTex::new_dummy(&device, &queue, "void_custom_bg", [7, 7, 13, 255]);

        // Diffuse Fluid
        let df_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("diffuse_fluid_shader"),
            source: wgpu::ShaderSource::Wgsl(DIFFUSE_FLUID_WGSL.into()),
        });
        let df_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("diffuse_fluid_bgl"),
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
        let df_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("diffuse_fluid_pl"),
            bind_group_layouts: &[&df_bgl],
            push_constant_ranges: &[],
        });
        let diffuse_fluid_pipeline = Self::create_fullscreen_pipeline(
            &device,
            "diffuse_fluid_pipe",
            &df_pl,
            &df_mod,
            DIFFUSE_FBO_FORMAT,
            None,
        );
        let diffuse_fluid_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("diffuse_fluid_buf"),
            contents: bytemuck::bytes_of(&DiffuseFluidUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let diffuse_fluid_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("diffuse_fluid_bg"),
            layout: &df_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: diffuse_fluid_buf.as_entire_binding(),
            }],
        });

        // Diffuse Spicy
        let ds_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("diffuse_spicy_shader"),
            source: wgpu::ShaderSource::Wgsl(DIFFUSE_SPICY_WGSL.into()),
        });
        let diffuse_spicy_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("diffuse_spicy_bgl"),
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
        let ds_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("diffuse_spicy_pl"),
            bind_group_layouts: &[&diffuse_spicy_bgl],
            push_constant_ranges: &[],
        });
        let diffuse_spicy_pipeline = Self::create_fullscreen_pipeline(
            &device,
            "diffuse_spicy_pipe",
            &ds_pl,
            &ds_mod,
            DIFFUSE_FBO_FORMAT,
            None,
        );
        let diffuse_spicy_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("diffuse_spicy_buf"),
            contents: bytemuck::bytes_of(&DiffuseSpicyUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let diffuse_spicy_bg = Self::build_diffuse_spicy_bg(
            &device,
            &diffuse_spicy_bgl,
            &diffuse_spicy_buf,
            &spicy_cover_tex.view,
            &linear_mirror_sampler,
        );

        // Background Composite + Starfield
        let bg_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bg_composite_shader"),
            source: wgpu::ShaderSource::Wgsl(BG_COMPOSITE_STARFIELD_WGSL.into()),
        });
        let bg_composite_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bg_composite_bgl"),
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
        let bg_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bg_composite_pl"),
            bind_group_layouts: &[&bg_composite_bgl],
            push_constant_ranges: &[],
        });
        let bg_composite_pipeline =
            Self::create_fullscreen_pipeline(&device, "bg_composite_pipe", &bg_pl, &bg_mod, format, None);
        let bg_composite_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("bg_composite_buf"),
            contents: bytemuck::bytes_of(&BgCompositeUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bg_composite_bg = Self::build_bg_composite_bg(
            &device,
            &bg_composite_bgl,
            &bg_composite_buf,
            &diffuse_fbo.view,
            &custom_bg_tex.view,
            &linear_clamp_sampler,
        );

        // Karaoke Blur
        let kb_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("karaoke_blur_shader"),
            source: wgpu::ShaderSource::Wgsl(KARAOKE_BLUR_WGSL.into()),
        });
        let karaoke_blur_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("karaoke_blur_bgl"),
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
        let kb_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("karaoke_blur_pl"),
            bind_group_layouts: &[&karaoke_blur_bgl],
            push_constant_ranges: &[],
        });
        let karaoke_blur_copy_pipeline = Self::create_fullscreen_pipeline(
            &device,
            "karaoke_blur_copy",
            &kb_pl,
            &kb_mod,
            format,
            None,
        );
        let karaoke_blur_over_pipeline = Self::create_fullscreen_pipeline(
            &device,
            "karaoke_blur_over",
            &kb_pl,
            &kb_mod,
            format,
            Some(BLEND_PREMUL_OVER),
        );
        let karaoke_blur_add_pipeline = Self::create_fullscreen_pipeline(
            &device,
            "karaoke_blur_add",
            &kb_pl,
            &kb_mod,
            format,
            Some(BLEND_ADDITIVE_PRESERVE_ALPHA),
        );
        let karaoke_blur_h_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("karaoke_blur_h_buf"),
            contents: bytemuck::bytes_of(&KaraokeBlurUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let karaoke_blur_v_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("karaoke_blur_v_buf"),
            contents: bytemuck::bytes_of(&KaraokeBlurUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        // UI Blit (+ GPU Directional Motion Blur)
        let ub_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ui_blit_shader"),
            source: wgpu::ShaderSource::Wgsl(UI_BLIT_WGSL.into()),
        });
        let ui_blit_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ui_blit_bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let ub_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ui_blit_pl"),
            bind_group_layouts: &[&ui_blit_bgl],
            push_constant_ranges: &[],
        });
        let ui_blit_pipeline = Self::create_fullscreen_pipeline(
            &device,
            "ui_blit_pipe",
            &ub_pl,
            &ub_mod,
            format,
            Some(BLEND_PREMUL_OVER),
        );
        let ui_blit_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("ui_blit_buf"),
            contents: bytemuck::bytes_of(&UiBlitUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let ui_blit_bg = Self::build_ui_blit_bg(
            &device,
            &ui_blit_bgl,
            &ui_layer.view,
            &linear_clamp_sampler,
            &ui_blit_buf,
        );

        // CoverBorder
        let cb_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cover_border_shader"),
            source: wgpu::ShaderSource::Wgsl(COVER_BORDER_WGSL.into()),
        });
        let cover_border_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cover_border_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let cb_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cover_border_pl"),
            bind_group_layouts: &[&cover_border_bgl],
            push_constant_ranges: &[],
        });
        let cover_border_pipeline = Self::create_quad_pipeline(
            &device,
            "cover_border_pipe",
            &cb_pl,
            &cb_mod,
            format,
            BLEND_PREMUL_OVER,
        );

        // Visualizer
        let vis_mod = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("visualizer_shader"),
            source: wgpu::ShaderSource::Wgsl(VISUALIZER_WGSL.into()),
        });
        let visualizer_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("visualizer_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let vis_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("visualizer_pl"),
            bind_group_layouts: &[&visualizer_bgl],
            push_constant_ranges: &[],
        });
        let visualizer_pipeline = Self::create_quad_pipeline(
            &device,
            "visualizer_pipe",
            &vis_pl,
            &vis_mod,
            format,
            BLEND_PREMUL_OVER,
        );

        Ok(Self {
            device,
            queue,
            surface,
            surface_config,
            format,
            width,
            height,
            pixels_per_point: pixels_per_point.max(0.5),
            has_ui_layer: false,
            egui_renderer,
            linear_clamp_sampler,
            linear_mirror_sampler,
            diffuse_fbo,
            ui_layer,
            karaoke_blur: None,
            capture_target: None,
            spicy_cover_tex,
            custom_bg_tex,
            diffuse_fluid_pipeline,
            diffuse_fluid_buf,
            diffuse_fluid_bg,
            diffuse_spicy_pipeline,
            diffuse_spicy_bgl,
            diffuse_spicy_buf,
            diffuse_spicy_bg,
            bg_composite_pipeline,
            bg_composite_bgl,
            bg_composite_buf,
            bg_composite_bg,
            karaoke_blur_bgl,
            karaoke_blur_copy_pipeline,
            karaoke_blur_over_pipeline,
            karaoke_blur_add_pipeline,
            karaoke_blur_h_buf,
            karaoke_blur_v_buf,
            ui_blit_bgl,
            ui_blit_pipeline,
            ui_blit_buf,
            ui_blit_bg,
            cover_border_bgl,
            cover_border_pipeline,
            cover_border_slots: Vec::with_capacity(8),
            visualizer_bgl,
            visualizer_pipeline,
            visualizer_slots: Vec::with_capacity(4),
            latest_scene: GpuSceneFrame::default(),
            live: LiveGpuDynamics::default(),
            live_spectrum: SpectrumSnapshot::default(),
        })
    }

    fn create_fullscreen_pipeline(
        device: &wgpu::Device,
        label: &str,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        blend: Option<wgpu::BlendState>,
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend,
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
        })
    }

    fn create_quad_pipeline(
        device: &wgpu::Device,
        label: &str,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
        blend: wgpu::BlendState,
    ) -> wgpu::RenderPipeline {
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    }

    fn build_diffuse_spicy_bg(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        buf: &wgpu::Buffer,
        cover_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("diffuse_spicy_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(cover_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    fn build_bg_composite_bg(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        buf: &wgpu::Buffer,
        diffuse_view: &wgpu::TextureView,
        custom_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bg_composite_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(diffuse_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(custom_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    fn build_blur_bg(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        buf: &wgpu::Buffer,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("karaoke_blur_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    fn build_ui_blit_bg(
        device: &wgpu::Device,
        bgl: &wgpu::BindGroupLayout,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        buf: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui_blit_bg"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buf.as_entire_binding(),
                },
            ],
        })
    }

    pub fn size_px(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    pub fn has_ui_layer(&self) -> bool {
        self.has_ui_layer
    }

    pub fn poll_reclaim(&self) {
        self.device.poll(wgpu::Maintain::Poll);
    }

    pub fn release_transient_targets(&mut self) {
        self.karaoke_blur = None;
        self.capture_target = None;
        self.device.poll(wgpu::Maintain::Poll);
    }

    pub fn is_vsync_fifo(&self) -> bool {
        self.surface_config.present_mode == wgpu::PresentMode::Fifo
    }

    fn ensure_karaoke_blur_targets(&mut self) {
        let w = self.width.max(1);
        let h = self.height.max(1);
        let need_alloc = self
            .karaoke_blur
            .as_ref()
            .map(|kb| kb.a.width != w || kb.a.height != h)
            .unwrap_or(true);
        if !need_alloc {
            return;
        }
        let a = OffscreenTarget::new(
            &self.device,
            "void_karaoke_blur_a",
            w,
            h,
            self.format,
            wgpu::TextureUsages::empty(),
        );
        let b = OffscreenTarget::new(
            &self.device,
            "void_karaoke_blur_b",
            w,
            h,
            self.format,
            wgpu::TextureUsages::empty(),
        );
        let h_bg = Self::build_blur_bg(
            &self.device,
            &self.karaoke_blur_bgl,
            &self.karaoke_blur_h_buf,
            &a.view,
            &self.linear_clamp_sampler,
        );
        let v_bg = Self::build_blur_bg(
            &self.device,
            &self.karaoke_blur_bgl,
            &self.karaoke_blur_v_buf,
            &b.view,
            &self.linear_clamp_sampler,
        );
        self.karaoke_blur = Some(KaraokeBlurTargets { a, b, h_bg, v_bg });
    }

    pub fn resize(&mut self, width: u32, height: u32, pixels_per_point: f32) {
        self.pixels_per_point = pixels_per_point.max(0.5);
        if width == 0 || height == 0 {
            return;
        }
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface.configure(&self.device, &self.surface_config);

        self.ui_layer = OffscreenTarget::new(
            &self.device,
            "void_ui_layer",
            width,
            height,
            self.format,
            wgpu::TextureUsages::empty(),
        );
        self.karaoke_blur = None;
        self.ui_blit_bg = Self::build_ui_blit_bg(
            &self.device,
            &self.ui_blit_bgl,
            &self.ui_layer.view,
            &self.linear_clamp_sampler,
            &self.ui_blit_buf,
        );
        self.capture_target = None;
        self.has_ui_layer = false;
    }

    pub fn sync_scene_from_app(&mut self, scene: GpuSceneFrame) {
        if !scene.is_karaoke_active {
            self.karaoke_blur = None;
        }
        if self.spicy_cover_tex.upload_if_changed(
            &self.device,
            &self.queue,
            "void_spicy_cover",
            scene.diffuse.spicy_cover_rgba.as_ref(),
        ) {
            self.diffuse_spicy_bg = Self::build_diffuse_spicy_bg(
                &self.device,
                &self.diffuse_spicy_bgl,
                &self.diffuse_spicy_buf,
                &self.spicy_cover_tex.view,
                &self.linear_mirror_sampler,
            );
        }
        if self.custom_bg_tex.upload_if_changed(
            &self.device,
            &self.queue,
            "void_custom_bg",
            scene.diffuse.custom_bg_rgba.as_ref(),
        ) {
            self.bg_composite_bg = Self::build_bg_composite_bg(
                &self.device,
                &self.bg_composite_bgl,
                &self.bg_composite_buf,
                &self.diffuse_fbo.view,
                &self.custom_bg_tex.view,
                &self.linear_clamp_sampler,
            );
        }
        if !self.live.initialized {
            self.live.initialized = true;
            self.live.diffuse_palette = scene.diffuse.palette;
            self.live.diffuse_time = scene.diffuse.time;
            self.live.beat.smooth_bass = scene.diffuse.bass;
            self.live.beat.smooth_rms = scene.diffuse.rms;
            self.live.beat.bounce_offset = scene.diffuse.bounce;
        }
        self.latest_scene = scene;
    }

    pub fn step_live_state(
        &mut self,
        dt: f32,
        spectrum: &SharedSpectrumState,
        telemetry: &AudioTelemetry,
    ) {
        let dt = dt.clamp(0.001, 0.05);
        let snap = spectrum.latest();
        self.live_spectrum = snap;
        let is_playing = telemetry.is_playing();
        let sound_live = telemetry.is_sound_live();
        let live_rms = telemetry.live_rms();

        let d = &self.latest_scene.diffuse;
        self.live.beat.step(
            dt,
            snap.bass_energy,
            live_rms,
            sound_live,
            d.live_beats_enabled,
            d.live_beats_strength,
        );

        self.live.anim_time += dt;
        let star_speed = 1.0 + self.live.beat.smooth_rms * 2.2;
        self.live.starfield_time += dt * star_speed;

        let cur_speed = self.live.beat.diffuse_speed(d.speed_min, d.speed_max);
        self.live.diffuse_time += dt * cur_speed * 0.65;

        let pal_alpha = 1.0 - (-3.6 * dt).exp();
        self.live.diffuse_palette = self
            .live
            .diffuse_palette
            .lerp(&d.target_palette, pal_alpha);

        // Live GPU playhead glide while UI layer is frozen (Layer Split)
        if is_playing {
            let pos = telemetry.position_secs();
            for slot in &mut self.latest_scene.visualizers {
                if !slot.is_dragging && slot.duration_secs > 0.05 {
                    let eff = slot.drag_preview_secs.unwrap_or(pos).clamp(0.0, slot.duration_secs);
                    slot.progress = (eff / slot.duration_secs).clamp(0.0, 1.0) as f32;
                }
            }
        }
    }

    pub fn update_ui_layer(
        &mut self,
        textures_delta: &TexturesDelta,
        clipped_primitives: &[ClippedPrimitive],
        screen_desc: &ScreenDescriptor,
    ) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        for (id, delta) in &textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, delta);
        }

        let segments = split_ui_segments(clipped_primitives);
        let mut first_ui_draw = true;

        for seg in segments {
            match seg {
                UiSegment::Normal(prims) => {
                    if prims.is_empty() && !first_ui_draw {
                        continue;
                    }
                    let mut encoder =
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("ui_layer_normal_enc"),
                            });
                    let user_cmds = self.egui_renderer.update_buffers(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        &prims,
                        screen_desc,
                    );
                    {
                        let load = if first_ui_draw {
                            wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT)
                        } else {
                            wgpu::LoadOp::Load
                        };
                        let rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("ui_layer_normal_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &self.ui_layer.view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load,
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });
                        self.egui_renderer.render(
                            &mut rpass.forget_lifetime(),
                            &prims,
                            screen_desc,
                        );
                    }
                    if user_cmds.is_empty() {
                        self.queue.submit(std::iter::once(encoder.finish()));
                    } else {
                        let mut subs = Vec::with_capacity(user_cmds.len() + 1);
                        subs.extend(user_cmds);
                        subs.push(encoder.finish());
                        self.queue.submit(subs);
                    }
                    first_ui_draw = false;
                }
                UiSegment::Blur {
                    prims,
                    viewport_rect,
                    blur_radius_px,
                    intensity,
                    additive_glow,
                } => {
                    if prims.is_empty() {
                        continue;
                    }
                    if first_ui_draw {
                        let mut clr_enc = self.device.create_command_encoder(
                            &wgpu::CommandEncoderDescriptor {
                                label: Some("ui_layer_clear_enc"),
                            },
                        );
                        {
                            let _ = clr_enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                                label: Some("ui_layer_clear_pass"),
                                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                    view: &self.ui_layer.view,
                                    resolve_target: None,
                                    ops: wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                        store: wgpu::StoreOp::Store,
                                    },
                                })],
                                depth_stencil_attachment: None,
                                timestamp_writes: None,
                                occlusion_query_set: None,
                            });
                        }
                        self.queue.submit(std::iter::once(clr_enc.finish()));
                        first_ui_draw = false;
                    }

                    self.ensure_karaoke_blur_targets();
                    let Some(ref kb) = self.karaoke_blur else {
                        continue;
                    };
                    let fb_w = kb.a.width;
                    let fb_h = kb.a.height;
                    let ppp = screen_desc.pixels_per_point;
                    let mut encoder =
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("karaoke_blur_enc"),
                            });
                    let user_cmds = self.egui_renderer.update_buffers(
                        &self.device,
                        &self.queue,
                        &mut encoder,
                        &prims,
                        screen_desc,
                    );
                    // 1. Render background/glow karaoke lyrics at full native res to texture A
                    {
                        let rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("karaoke_full_res_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &kb.a.view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });
                        self.egui_renderer.render(
                            &mut rpass.forget_lifetime(),
                            &prims,
                            screen_desc,
                        );
                    }

                    // 2. Horizontal blur A -> B at native resolution
                    let radius_px = (blur_radius_px * ppp).clamp(0.0, 36.0);
                    let vp_px = [
                        viewport_rect.left() * ppp,
                        viewport_rect.top() * ppp,
                        viewport_rect.right() * ppp,
                        viewport_rect.bottom() * ppp,
                    ];
                    let u_h = KaraokeBlurUniforms {
                        params: [1.0, 0.0, radius_px, 1.0],
                        dest_info: [fb_w as f32, fb_h as f32, 0.0, 0.0],
                        vp_px,
                    };
                    self.queue
                        .write_buffer(&self.karaoke_blur_h_buf, 0, bytemuck::bytes_of(&u_h));
                    {
                        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("karaoke_blur_h_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &kb.b.view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });
                        rpass.set_pipeline(&self.karaoke_blur_copy_pipeline);
                        rpass.set_bind_group(0, &kb.h_bg, &[]);
                        if let Some((sx, sy, sw, sh)) = rect_to_scissor(
                            viewport_rect.expand(blur_radius_px + 8.0),
                            ppp,
                            fb_w,
                            fb_h,
                        ) {
                            rpass.set_scissor_rect(sx, sy, sw, sh);
                        }
                        rpass.draw(0..3, 0..1);
                    }

                    // 3. Vertical blur B -> ui_layer with top/bottom smooth edge mask
                    let u_v = KaraokeBlurUniforms {
                        params: [0.0, 1.0, radius_px, intensity.clamp(0.0, 2.0)],
                        dest_info: [
                            fb_w as f32,
                            fb_h as f32,
                            if additive_glow { 1.0 } else { 0.0 },
                            1.0,
                        ],
                        vp_px,
                    };
                    self.queue
                        .write_buffer(&self.karaoke_blur_v_buf, 0, bytemuck::bytes_of(&u_v));
                    if let Some((sx, sy, sw, sh)) =
                        rect_to_scissor(viewport_rect, ppp, self.width, self.height)
                    {
                        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("karaoke_blur_v_pass"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: &self.ui_layer.view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Load,
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                        });
                        let pipe = if additive_glow {
                            &self.karaoke_blur_add_pipeline
                        } else {
                            &self.karaoke_blur_over_pipeline
                        };
                        rpass.set_pipeline(pipe);
                        rpass.set_bind_group(0, &kb.v_bg, &[]);
                        rpass.set_scissor_rect(sx, sy, sw, sh);
                        rpass.draw(0..3, 0..1);
                    }

                    if user_cmds.is_empty() {
                        self.queue.submit(std::iter::once(encoder.finish()));
                    } else {
                        let mut subs = Vec::with_capacity(user_cmds.len() + 1);
                        subs.extend(user_cmds);
                        subs.push(encoder.finish());
                        self.queue.submit(subs);
                    }
                }
            }
        }

        if first_ui_draw {
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("ui_layer_empty_clear"),
                });
            {
                let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ui_layer_empty_clear_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.ui_layer.view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }

        for id in &textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        self.has_ui_layer = true;
    }

    /// Applies egui `TexturesDelta` while minimized or hidden in tray so freed textures
    /// (e.g. cleared ThumbAtlas) never leak in VRAM and newly uploaded fonts/covers survive restore.
    pub fn apply_textures_delta(&mut self, textures_delta: &TexturesDelta) {
        for (id, delta) in &textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, delta);
        }
        for id in &textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        if !textures_delta.free.is_empty() {
            self.device.poll(wgpu::Maintain::Poll);
        }
    }

    pub fn render_frame(&mut self, capture_rgba: bool) -> Result<Option<(u32, u32, Vec<u8>)>, wgpu::SurfaceError> {
        if self.width == 0 || self.height == 0 {
            return Ok(None);
        }

        let frame = match self.surface.get_current_texture() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.surface.configure(&self.device, &self.surface_config);
                self.surface.get_current_texture()?
            }
            Err(e) => return Err(e),
        };
        let swap_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("void_compositor_frame"),
            });

        self.write_pass_uniforms();

        // Pass 0: Low-res Diffuse FBO (640x360) when Diffuse Fluid or Spicy is active
        match self.latest_scene.bg_mode {
            BackgroundGpuMode::DiffuseFluid => {
                let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("diffuse_fluid_fbo_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.diffuse_fbo.view,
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
                rpass.set_pipeline(&self.diffuse_fluid_pipeline);
                rpass.set_bind_group(0, &self.diffuse_fluid_bg, &[]);
                rpass.draw(0..3, 0..1);
            }
            BackgroundGpuMode::DiffuseSpicy => {
                let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("diffuse_spicy_fbo_pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.diffuse_fbo.view,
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
                rpass.set_pipeline(&self.diffuse_spicy_pipeline);
                rpass.set_bind_group(0, &self.diffuse_spicy_bg, &[]);
                rpass.draw(0..3, 0..1);
            }
            _ => {}
        }

        // Helper closure to record Pass 1 + Pass 2 + Pass 3 into any target TextureView
        self.encode_scene_into_target(&mut encoder, &swap_view);

        let mut readback_info = None;
        if capture_rgba {
            let need_new = self
                .capture_target
                .as_ref()
                .map(|c| c.width != self.width || c.height != self.height)
                .unwrap_or(true);
            if need_new {
                self.capture_target = Some(OffscreenTarget::new(
                    &self.device,
                    "void_capture_target",
                    self.width,
                    self.height,
                    self.format,
                    wgpu::TextureUsages::COPY_SRC,
                ));
            }
            if let Some(ref cap) = self.capture_target {
                self.encode_scene_into_target(&mut encoder, &cap.view);
                let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
                let unpadded_bpr = self.width * 4;
                let padded_bpr = ((unpadded_bpr + align - 1) / align) * align;
                let buf_size = (padded_bpr as u64) * (self.height as u64);
                let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("void_capture_staging"),
                    size: buf_size,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &cap._tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &staging,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(padded_bpr),
                            rows_per_image: Some(self.height),
                        },
                    },
                    wgpu::Extent3d {
                        width: self.width,
                        height: self.height,
                        depth_or_array_layers: 1,
                    },
                );
                readback_info = Some((staging, unpadded_bpr, padded_bpr));
            }
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        frame.present();

        if let Some((staging, unpadded_bpr, padded_bpr)) = readback_info {
            let slice = staging.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |res| {
                let _ = tx.send(res);
            });
            self.device.poll(wgpu::Maintain::Wait);
            if matches!(rx.recv(), Ok(Ok(()))) {
                let mapped = slice.get_mapped_range();
                let mut rgba = Vec::with_capacity((self.width * self.height * 4) as usize);
                let is_bgra = matches!(
                    self.format,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                );
                for y in 0..self.height as usize {
                    let row = &mapped[y * padded_bpr as usize..y * padded_bpr as usize + unpadded_bpr as usize];
                    if is_bgra {
                        for px in row.chunks_exact(4) {
                            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                        }
                    } else {
                        rgba.extend_from_slice(row);
                    }
                }
                drop(mapped);
                staging.unmap();
                return Ok(Some((self.width, self.height, rgba)));
            }
        }

        Ok(None)
    }

    fn encode_scene_into_target(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
    ) {
        // Pass 1: Background composite + Starfield
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("bg_composite_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 7.0 / 255.0,
                            g: 7.0 / 255.0,
                            b: 13.0 / 255.0,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(&self.bg_composite_pipeline);
            rpass.set_bind_group(0, &self.bg_composite_bg, &[]);
            rpass.draw(0..3, 0..1);
        }

        // Pass 2: Blit cached UI layer
        if self.has_ui_layer {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui_blit_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rpass.set_pipeline(&self.ui_blit_pipeline);
            rpass.set_bind_group(0, &self.ui_blit_bg, &[]);
            rpass.draw(0..3, 0..1);
        }

        // Pass 3: Live GPU CoverBorders & Visualizers (scissored cleanly, suppressed under modals)
        if !self.latest_scene.suppress_gpu_overlays
            && (!self.latest_scene.cover_borders.is_empty()
                || !self.latest_scene.visualizers.is_empty())
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gpu_overlays_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            if !self.latest_scene.cover_borders.is_empty() {
                rpass.set_pipeline(&self.cover_border_pipeline);
                for (idx, slot) in self.latest_scene.cover_borders.iter().enumerate() {
                    if let Some((sx, sy, sw, sh)) = rect_to_scissor(
                        slot.clip_rect.intersect(slot.rect.expand(18.0)),
                        self.pixels_per_point,
                        self.width,
                        self.height,
                    ) {
                        if let Some(sb) = self.cover_border_slots.get(idx) {
                            rpass.set_scissor_rect(sx, sy, sw, sh);
                            rpass.set_bind_group(0, &sb.bg, &[]);
                            rpass.draw(0..4, 0..1);
                        }
                    }
                }
            }

            if !self.latest_scene.visualizers.is_empty() {
                rpass.set_pipeline(&self.visualizer_pipeline);
                for (idx, slot) in self.latest_scene.visualizers.iter().enumerate() {
                    if let Some((sx, sy, sw, sh)) = rect_to_scissor(
                        slot.clip_rect.intersect(slot.bar_rect.expand(16.0)),
                        self.pixels_per_point,
                        self.width,
                        self.height,
                    ) {
                        if let Some(sb) = self.visualizer_slots.get(idx) {
                            rpass.set_scissor_rect(sx, sy, sw, sh);
                            rpass.set_bind_group(0, &sb.bg, &[]);
                            rpass.draw(0..4, 0..1);
                        }
                    }
                }
            }
        }
    }

    fn write_pass_uniforms(&mut self) {
        let d = &self.latest_scene.diffuse;
        let shell_w = (self.latest_scene.shell_rect.width() * self.pixels_per_point).max(1.0);
        let shell_h = (self.latest_scene.shell_rect.height() * self.pixels_per_point).max(1.0);
        let shell_aspect = shell_w / shell_h;

        let pal = if self.latest_scene.bg_mode == BackgroundGpuMode::DiffuseSpicy {
            let mut p = self.live.diffuse_palette;
            let spread = |c: [f32; 3]| -> f32 {
                c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
            };
            let max_chroma = spread(p.primary)
                .max(spread(p.secondary))
                .max(spread(p.tertiary));
            if max_chroma < 0.10 {
                p.primary = [0.86, 0.22, 0.68];
                p.secondary = [0.14, 0.34, 0.94];
                p.tertiary = [0.12, 0.58, 0.64];
                p.deep = [0.05, 0.05, 0.13];
            }
            p
        } else {
            self.live.diffuse_palette
        };

        let dyn_scale = d.scale * (1.0 - self.live.beat.bounce_offset.max(0.0) * 0.05);
        let df_u = DiffuseFluidUniforms {
            v0: [
                self.live.diffuse_time,
                dyn_scale,
                self.live.beat.smooth_bass,
                self.live.beat.smooth_rms,
            ],
            v1: [
                self.live.beat.bounce_offset,
                if d.perf { 1.0 } else { 0.0 },
                d.brightness,
                d.saturation,
            ],
            v2: [d.warp_strength, shell_aspect, 0.0, 0.0],
            c_primary: [pal.primary[0], pal.primary[1], pal.primary[2], 1.0],
            c_secondary: [pal.secondary[0], pal.secondary[1], pal.secondary[2], 1.0],
            c_tertiary: [pal.tertiary[0], pal.tertiary[1], pal.tertiary[2], 1.0],
            c_deep: [pal.deep[0], pal.deep[1], pal.deep[2], 1.0],
        };
        self.queue
            .write_buffer(&self.diffuse_fluid_buf, 0, bytemuck::bytes_of(&df_u));

        let ds_u = DiffuseSpicyUniforms {
            v0: [
                self.live.diffuse_time,
                dyn_scale,
                self.live.beat.smooth_bass,
                self.live.beat.smooth_rms,
            ],
            v1: [
                self.live.beat.bounce_offset,
                if d.has_cover && d.spicy_cover_rgba.is_some() && !d.lock_default_palette {
                    1.0
                } else {
                    0.0
                },
                d.brightness,
                d.saturation,
            ],
            v2: [
                d.warp_strength,
                shell_aspect,
                if d.perf { 1.0 } else { 0.0 },
                0.0,
            ],
            c_primary: [pal.primary[0], pal.primary[1], pal.primary[2], 1.0],
            c_secondary: [pal.secondary[0], pal.secondary[1], pal.secondary[2], 1.0],
            c_tertiary: [pal.tertiary[0], pal.tertiary[1], pal.tertiary[2], 1.0],
            c_deep: [pal.deep[0], pal.deep[1], pal.deep[2], 1.0],
        };
        self.queue
            .write_buffer(&self.diffuse_spicy_buf, 0, bytemuck::bytes_of(&ds_u));

        let (mode_id, gp, gs, gt) = match self.latest_scene.bg_mode {
            BackgroundGpuMode::SolidShell => (0.0, [0.0; 3], [0.0; 3], [0.0; 3]),
            BackgroundGpuMode::LibraryGlow {
                primary,
                secondary,
                tertiary,
            } => (1.0, primary, secondary, tertiary),
            BackgroundGpuMode::DiffuseFluid => (2.0, [0.0; 3], [0.0; 3], [0.0; 3]),
            BackgroundGpuMode::DiffuseSpicy => (3.0, [0.0; 3], [0.0; 3], [0.0; 3]),
            BackgroundGpuMode::CustomWallpaper => (4.0, [0.0; 3], [0.0; 3], [0.0; 3]),
        };

        let ppp = self.pixels_per_point;
        let sr = self.latest_scene.shell_rect;
        let sf = &self.latest_scene.starfield;
        let bg_u = BgCompositeUniforms {
            screen: [
                self.width as f32,
                self.height as f32,
                mode_id,
                self.latest_scene.shell_rounding * ppp,
            ],
            shell_px: [sr.left() * ppp, sr.top() * ppp, sr.right() * ppp, sr.bottom() * ppp],
            audio: [
                self.live.diffuse_time,
                self.live.beat.smooth_bass,
                self.live.beat.smooth_rms,
                self.live.beat.bounce_offset,
            ],
            style: [
                if d.fluted { 1.0 } else { 0.0 },
                d.brightness,
                d.vignette,
                d.custom_bg_dim,
            ],
            star_ctrl: [
                if sf.enabled { 1.0 } else { 0.0 },
                sf.intensity,
                sf.pointer_norm[0],
                sf.pointer_norm[1],
            ],
            star_accent: [
                sf.accent_rgb[0],
                sf.accent_rgb[1],
                sf.accent_rgb[2],
                self.live.starfield_time,
            ],
            glow_primary: [gp[0], gp[1], gp[2], 1.0],
            glow_secondary: [gs[0], gs[1], gs[2], 1.0],
            glow_tertiary: [gt[0], gt[1], gt[2], 1.0],
        };
        self.queue
            .write_buffer(&self.bg_composite_buf, 0, bytemuck::bytes_of(&bg_u));

        let mb = &self.latest_scene.motion_blur;
        let ui_blit_u = if mb.enabled
            && mb.amount > 0.02
            && mb.stage_rect.is_positive()
            && !self.latest_scene.suppress_gpu_overlays
        {
            let w_f = (self.width as f32).max(1.0);
            let h_f = (self.height as f32).max(1.0);
            let u0 = (mb.stage_rect.left() * ppp / w_f).clamp(0.0, 1.0);
            let v0 = (mb.stage_rect.top() * ppp / h_f).clamp(0.0, 1.0);
            let u1 = (mb.stage_rect.right() * ppp / w_f).clamp(0.0, 1.0);
            let v1 = (mb.stage_rect.bottom() * ppp / h_f).clamp(0.0, 1.0);
            let mut px_x = mb.velocity_dp[0] * (0.018 * mb.amount * ppp);
            let mut px_y = mb.velocity_dp[1] * (0.018 * mb.amount * ppp);
            let mag = (px_x * px_x + px_y * px_y).sqrt();
            let max_px = (30.0 * mb.amount * ppp).clamp(0.0, 52.0 * ppp);
            if mag > max_px && mag > 1e-4 {
                let s = max_px / mag;
                px_x *= s;
                px_y *= s;
            }
            if mag > 0.75 && u1 > u0 && v1 > v0 {
                UiBlitUniforms {
                    stage_uv: [u0, v0, u1, v1],
                    vel_uv: [px_x / w_f, px_y / h_f, 1.0, 0.0],
                }
            } else {
                UiBlitUniforms::zeroed()
            }
        } else {
            UiBlitUniforms::zeroed()
        };
        self.queue
            .write_buffer(&self.ui_blit_buf, 0, bytemuck::bytes_of(&ui_blit_u));

        let screen_dp_w = (self.width as f32 / ppp).max(1.0);
        let screen_dp_h = (self.height as f32 / ppp).max(1.0);

        // CoverBorder uniform slots
        let need_cb = self.latest_scene.cover_borders.len();
        while self.cover_border_slots.len() < need_cb {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cover_border_slot_buf"),
                size: std::mem::size_of::<CoverBorderUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cover_border_slot_bg"),
                layout: &self.cover_border_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                }],
            });
            self.cover_border_slots.push(SlotBuffer { buf, bg });
        }
        for (i, slot) in self.latest_scene.cover_borders.iter().enumerate() {
            let u = pack_cover_border_uniform(
                slot,
                screen_dp_w,
                screen_dp_h,
                ppp,
                self.live.anim_time,
                self.live.beat.smooth_bass,
            );
            self.queue
                .write_buffer(&self.cover_border_slots[i].buf, 0, bytemuck::bytes_of(&u));
        }

        // Visualizer uniform slots (downsample 64 FFT bands to 32 smoothly via averaged pairs)
        let mut bands32 = [[0.0_f32; 4]; 8];
        for b in 0..32 {
            let v = 0.5 * (self.live_spectrum.bands[b * 2] + self.live_spectrum.bands[b * 2 + 1]);
            bands32[b >> 2][b & 3] = v;
        }
        let max_energy = self
            .live_spectrum
            .max_energy
            .max(self.live_spectrum.bands.iter().copied().fold(0.0_f32, f32::max));

        let need_vis = self.latest_scene.visualizers.len();
        while self.visualizer_slots.len() < need_vis {
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("visualizer_slot_buf"),
                size: std::mem::size_of::<VisualizerUniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("visualizer_slot_bg"),
                layout: &self.visualizer_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buf.as_entire_binding(),
                }],
            });
            self.visualizer_slots.push(SlotBuffer { buf, bg });
        }
        for (i, slot) in self.latest_scene.visualizers.iter().enumerate() {
            let u = pack_visualizer_uniform(
                slot,
                screen_dp_w,
                screen_dp_h,
                self.live.anim_time,
                max_energy,
                bands32,
            );
            self.queue
                .write_buffer(&self.visualizer_slots[i].buf, 0, bytemuck::bytes_of(&u));
        }
    }
}

fn pack_cover_border_uniform(
    slot: &CoverBorderGpuSlot,
    screen_dp_w: f32,
    screen_dp_h: f32,
    ppp: f32,
    anim_time: f32,
    bass: f32,
) -> CoverBorderUniforms {
    let outer = slot.rect.expand(16.0);
    CoverBorderUniforms {
        screen_outer: [screen_dp_w, screen_dp_h, outer.left(), outer.top()],
        outer_br: [outer.right(), outer.bottom(), ppp, 0.0],
        inner_rect: [
            slot.rect.left(),
            slot.rect.top(),
            slot.rect.right(),
            slot.rect.bottom(),
        ],
        anim: [slot.corner_radius, anim_time, bass, slot.bloom_strength],
        c_primary: [slot.primary_rgb[0], slot.primary_rgb[1], slot.primary_rgb[2], 1.0],
        c_secondary: [
            slot.secondary_rgb[0],
            slot.secondary_rgb[1],
            slot.secondary_rgb[2],
            1.0,
        ],
        c_tertiary: [
            slot.tertiary_rgb[0],
            slot.tertiary_rgb[1],
            slot.tertiary_rgb[2],
            1.0,
        ],
        c_accent: [slot.accent_rgb[0], slot.accent_rgb[1], slot.accent_rgb[2], 1.0],
    }
}

fn pack_visualizer_uniform(
    slot: &VisualizerGpuSlot,
    screen_dp_w: f32,
    screen_dp_h: f32,
    anim_time: f32,
    max_energy: f32,
    bands: [[f32; 4]; 8],
) -> VisualizerUniforms {
    VisualizerUniforms {
        screen_bar: [
            screen_dp_w,
            screen_dp_h,
            slot.bar_rect.left(),
            slot.bar_rect.top(),
        ],
        bar_br: [
            slot.bar_rect.right(),
            slot.bar_rect.bottom(),
            16.0,
            slot.progress,
        ],
        mode: [
            slot.style_id as f32,
            if slot.visualizer_enabled { 1.0 } else { 0.0 },
            if slot.seek_enabled { 1.0 } else { 0.0 },
            slot.height,
        ],
        opts: [
            slot.sensitivity,
            slot.line_thickness,
            slot.hover_t,
            if slot.show_seek_dot { 1.0 } else { 0.0 },
        ],
        timing: [
            if slot.compact { 1.0 } else { 0.0 },
            slot.bloom_strength,
            anim_time,
            max_energy,
        ],
        accent_rgba: slot.accent_rgba,
        unplayed_rgba: [slot.unplayed_rgb[0], slot.unplayed_rgb[1], slot.unplayed_rgb[2], 1.0],
        bands,
    }
}

fn rect_to_scissor(rect: Rect, ppp: f32, fb_w: u32, fb_h: u32) -> Option<(u32, u32, u32, u32)> {
    if !rect.is_positive() {
        return None;
    }
    let x0 = (rect.left() * ppp).floor().max(0.0) as u32;
    let y0 = (rect.top() * ppp).floor().max(0.0) as u32;
    let x1 = (rect.right() * ppp).ceil().clamp(0.0, fb_w as f32) as u32;
    let y1 = (rect.bottom() * ppp).ceil().clamp(0.0, fb_h as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some((x0, y0, x1 - x0, y1 - y0))
}

fn split_ui_segments(clipped_primitives: &[ClippedPrimitive]) -> Vec<UiSegment> {
    let mut segments = Vec::new();
    let mut cur_normal = Vec::new();
    let mut in_blur = false;
    let mut cur_blur = Vec::new();

    for cp in clipped_primitives {
        if let Primitive::Callback(ref cb) = cp.primitive {
            if let Some(marker) = cb.callback.downcast_ref::<KaraokeBlurMarker>() {
                match *marker {
                    KaraokeBlurMarker::Begin => {
                        if !cur_normal.is_empty() {
                            segments.push(UiSegment::Normal(std::mem::take(&mut cur_normal)));
                        }
                        in_blur = true;
                    }
                    KaraokeBlurMarker::End {
                        viewport_rect,
                        blur_radius_px,
                        intensity,
                        additive_glow,
                    } => {
                        in_blur = false;
                        segments.push(UiSegment::Blur {
                            prims: std::mem::take(&mut cur_blur),
                            viewport_rect,
                            blur_radius_px,
                            intensity,
                            additive_glow,
                        });
                    }
                }
                continue;
            }
        }

        if in_blur {
            cur_blur.push(cp.clone());
        } else {
            cur_normal.push(cp.clone());
        }
    }

    if !cur_blur.is_empty() {
        cur_normal.extend(cur_blur);
    }
    if !cur_normal.is_empty() || segments.is_empty() {
        segments.push(UiSegment::Normal(cur_normal));
    }
    segments
}
