use std::{
    borrow::Cow,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{anyhow, Context, Result};
use egui_wgpu::{Renderer as EguiRenderer, ScreenDescriptor};
use egui_winit::State as EguiWinitState;
use wgpu::util::DeviceExt;
use winit::{event::WindowEvent, window::Window};

use crate::{
    config::GraphicsApi,
    render::{
        globe::{
            build_dynamic_globe_geometry, build_static_globe_geometry, GlobeCamera, GlobeUniforms,
            GlobeVertex, InstanceData, ATMOS_SHADER, BLOOM_BLUR_SHADER, BLOOM_THRESHOLD_SHADER,
            CLOUD_AURORA_SHADER, COMPOSITE_SHADER, GLOBE_SHADER, INSTANCE_SHADER, STARFIELD_SHADER,
        },
        world_map::{MapNodeLabel, MapOverlay},
    },
    sim::{RegionId, Simulation},
};

use super::RendererInfo;

struct ScaledMapTarget {
    _hdr_texture: wgpu::Texture,
    hdr_view: wgpu::TextureView,
    _depth_texture: wgpu::Texture,
    depth_view: wgpu::TextureView,
    _bright_texture: wgpu::Texture,
    bright_view: wgpu::TextureView,
    _blur_texture: wgpu::Texture,
    blur_view: wgpu::TextureView,
    _bloom_texture: wgpu::Texture,
    bloom_view: wgpu::TextureView,
    threshold_bind_group: wgpu::BindGroup,
    blur_horizontal_bind_group: wgpu::BindGroup,
    blur_vertical_bind_group: wgpu::BindGroup,
    composite_bind_group: wgpu::BindGroup,
    screenshot_composite_bind_group: wgpu::BindGroup,
    size: [u32; 2],
}

pub struct WgpuBackend {
    _instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    egui_renderer: EguiRenderer,
    starfield_pipeline: wgpu::RenderPipeline,
    globe_tri_pipeline: wgpu::RenderPipeline,
    hub_mesh_pipeline: wgpu::RenderPipeline,
    globe_line_pipeline: wgpu::RenderPipeline,
    cloud_pipeline: wgpu::RenderPipeline,
    instance_pipeline: wgpu::RenderPipeline,
    atmos_pipeline: wgpu::RenderPipeline,
    map_bind_group: wgpu::BindGroup,
    map_uniform_buffer: wgpu::Buffer,
    bloom_threshold_pipeline: wgpu::RenderPipeline,
    bloom_blur_pipeline: wgpu::RenderPipeline,
    composite_pipeline: wgpu::RenderPipeline,
    screenshot_composite_pipeline: wgpu::RenderPipeline,
    post_source_layout: wgpu::BindGroupLayout,
    post_blur_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    post_sampler: wgpu::Sampler,
    blur_horizontal_uniform: wgpu::Buffer,
    blur_vertical_uniform: wgpu::Buffer,
    composite_uniform: wgpu::Buffer,
    screenshot_composite_uniform: wgpu::Buffer,
    scaled_map_target: Option<ScaledMapTarget>,
    render_scale: f32,
    ocean_vertex_buffer: wgpu::Buffer,
    ocean_index_buffer: wgpu::Buffer,
    ocean_index_count: u32,
    land_vertex_buffer: wgpu::Buffer,
    land_vertex_count: u32,
    coast_vertex_buffer: wgpu::Buffer,
    coast_vertex_count: u32,
    cloud_vertex_buffer: wgpu::Buffer,
    cloud_index_buffer: wgpu::Buffer,
    cloud_index_count: u32,
    city_instance_buffer: wgpu::Buffer,
    city_instance_count: u32,
    satellite_instance_buffer: wgpu::Buffer,
    satellite_instance_count: u32,
    atmos_vertex_buffer: wgpu::Buffer,
    atmos_index_buffer: wgpu::Buffer,
    atmos_index_count: u32,
    api: GraphicsApi,
    adapter_name: String,
    camera: GlobeCamera,
    bloom_intensity: f32,
    atmosphere_intensity: f32,
    star_density: f32,
    reduce_motion: bool,
    simulation: Simulation,
    overlay: MapOverlay,
    started_at: Instant,
    screenshot_requested: bool,
    screenshot_result: Option<Result<PathBuf, String>>,
}

impl WgpuBackend {
    pub async fn new(window: Arc<Window>, preference: GraphicsApi, vsync: bool) -> Result<Self> {
        let attempts: &[GraphicsApi] = match preference {
            GraphicsApi::Auto => &[
                GraphicsApi::DirectX12,
                GraphicsApi::Vulkan,
                GraphicsApi::OpenGL,
            ],
            GraphicsApi::DirectX12 => &[
                GraphicsApi::DirectX12,
                GraphicsApi::Vulkan,
                GraphicsApi::OpenGL,
            ],
            GraphicsApi::Vulkan => &[
                GraphicsApi::Vulkan,
                GraphicsApi::DirectX12,
                GraphicsApi::OpenGL,
            ],
            GraphicsApi::OpenGL => &[
                GraphicsApi::OpenGL,
                GraphicsApi::Vulkan,
                GraphicsApi::DirectX12,
            ],
            GraphicsApi::DirectX11Fallback => &[
                GraphicsApi::DirectX11Fallback,
                GraphicsApi::Vulkan,
                GraphicsApi::DirectX12,
            ],
        };
        let mut failures = Vec::new();
        for &api in attempts {
            match Self::try_new(Arc::clone(&window), api, vsync).await {
                Ok(renderer) => return Ok(renderer),
                Err(error) => failures.push(format!("{api:?}: {error:#}")),
            }
        }
        Err(anyhow!(
            "No supported graphics backend could create a device:\n{}",
            failures.join("\n")
        ))
    }

    async fn try_new(window: Arc<Window>, api: GraphicsApi, vsync: bool) -> Result<Self> {
        let backends = match api {
            GraphicsApi::DirectX12 => wgpu::Backends::DX12,
            GraphicsApi::Vulkan => wgpu::Backends::VULKAN,
            GraphicsApi::Auto | GraphicsApi::OpenGL | GraphicsApi::DirectX11Fallback => {
                wgpu::Backends::GL
            }
        };
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends,
            ..Default::default()
        });
        let surface = instance
            .create_surface(Arc::clone(&window))
            .context("Could not create the window surface")?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                force_fallback_adapter: false,
            })
            .await
            .context("No compatible GPU adapter was found")?;
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("NEURAL CORE device"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::default(),
                    memory_hints: wgpu::MemoryHints::Performance,
                },
                None,
            )
            .await
            .context("Could not create the GPU device")?;
        let capabilities = surface.get_capabilities(&adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .or_else(|| capabilities.formats.first().copied())
            .context("The graphics surface has no supported color format")?;
        let hdr_format = wgpu::TextureFormat::Rgba16Float;
        if !adapter
            .get_texture_format_features(hdr_format)
            .allowed_usages
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
            || !adapter
                .get_texture_format_features(hdr_format)
                .flags
                .contains(
                    wgpu::TextureFormatFeatureFlags::FILTERABLE
                        | wgpu::TextureFormatFeatureFlags::BLENDABLE,
                )
        {
            anyhow::bail!(
                "The selected adapter cannot render, sample, and filter an Rgba16Float HDR target."
            );
        }
        let present_mode = choose_present_mode(&capabilities.present_modes, vsync)
            .context("The graphics surface has no supported present mode")?;
        let size = window.inner_size();
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: capabilities
                .alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto),
            view_formats: vec![],
        };
        surface.configure(&device, &surface_config);

        let starfield_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3d space starfield shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(STARFIELD_SHADER)),
        });
        let globe_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3d planet earth shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(GLOBE_SHADER)),
        });
        let atmos_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("3d rayleigh atmosphere shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(ATMOS_SHADER)),
        });
        let cloud_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("procedural cloud and aurora shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(CLOUD_AURORA_SHADER)),
        });
        let instance_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("GPU procedural globe instances"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(INSTANCE_SHADER)),
        });
        let uniform_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d globe camera and sun uniforms"),
            contents: bytemuck::bytes_of(&GlobeUniforms {
                view_proj: [[0.0; 4]; 4],
                inv_view_proj: [[0.0; 4]; 4],
                camera_pos: [0.0, 0.0, 2.5, 1.0],
                sun_dir: [1.0, 0.3, 0.5, 0.0],
                params: [0.0, 0.0, 0.0, f32::from(u8::from(format.is_srgb()))],
                visual: [0.34, 0.35, 0.0, 0.0],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("3d globe uniform layout"),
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
        let map_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3d globe uniform bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform_buffer.as_entire_binding(),
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("3d globe pipeline layout"),
            bind_group_layouts: &[&bind_group_layout],
            push_constant_ranges: &[],
        });
        let vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GlobeVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x3,
                2 => Float32x4,
                3 => Float32,
                4 => Float32,
                5 => Float32
            ],
        };
        let starfield_pipeline =
            create_starfield_pipeline(&device, &starfield_shader, &pipeline_layout, hdr_format);
        let globe_tri_pipeline = create_globe_pipeline(
            &device,
            &globe_shader,
            &pipeline_layout,
            &vertex_layout,
            hdr_format,
            wgpu::PrimitiveTopology::TriangleList,
            Some(wgpu::Face::Back),
            true,
            wgpu::BlendState::ALPHA_BLENDING,
            "3d globe triangles",
        );
        let hub_mesh_pipeline = create_globe_pipeline(
            &device,
            &globe_shader,
            &pipeline_layout,
            &vertex_layout,
            hdr_format,
            wgpu::PrimitiveTopology::TriangleList,
            None,
            true,
            wgpu::BlendState::ALPHA_BLENDING,
            "3d hard-surface hub pylons",
        );
        let globe_line_pipeline = create_globe_pipeline(
            &device,
            &globe_shader,
            &pipeline_layout,
            &vertex_layout,
            hdr_format,
            wgpu::PrimitiveTopology::LineList,
            None,
            false,
            wgpu::BlendState::ALPHA_BLENDING,
            "3d globe lines and cables",
        );
        let cloud_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<GlobeVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4],
        };
        let cloud_pipeline = create_globe_pipeline(
            &device,
            &cloud_shader,
            &pipeline_layout,
            &cloud_vertex_layout,
            hdr_format,
            wgpu::PrimitiveTopology::TriangleList,
            None,
            false,
            wgpu::BlendState::ALPHA_BLENDING,
            "procedural cloud and aurora layer",
        );
        let instance_vertex_layout = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<InstanceData>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32,
                2 => Float32x3,
                3 => Float32,
                4 => Float32x4,
                5 => Float32,
                6 => Float32
            ],
        };
        let instance_pipeline = create_instance_pipeline(
            &device,
            &instance_shader,
            &pipeline_layout,
            &instance_vertex_layout,
            hdr_format,
        );
        let atmos_pipeline = create_globe_pipeline(
            &device,
            &atmos_shader,
            &pipeline_layout,
            &vertex_layout,
            hdr_format,
            wgpu::PrimitiveTopology::TriangleList,
            None,
            false,
            wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent::OVER,
            },
            "3d globe atmosphere",
        );
        let egui_renderer = EguiRenderer::new(&device, format, None, 1, false);
        let post_source_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("HDR bloom source layout"),
                entries: &[texture_layout_entry(0), sampler_layout_entry(1)],
            });
        let post_blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("separable bloom blur layout"),
            entries: &[
                texture_layout_entry(0),
                sampler_layout_entry(1),
                uniform_layout_entry(2),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("HDR scene and bloom composite layout"),
            entries: &[
                texture_layout_entry(0),
                texture_layout_entry(1),
                sampler_layout_entry(2),
                uniform_layout_entry(3),
            ],
        });
        let threshold_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("HDR emissive threshold extraction"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(BLOOM_THRESHOLD_SHADER)),
        });
        let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("separable Gaussian bloom blur"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(BLOOM_BLUR_SHADER)),
        });
        let composite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ACES filmic HDR bloom composite"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(COMPOSITE_SHADER)),
        });
        let threshold_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("HDR threshold pipeline layout"),
            bind_group_layouts: &[&post_source_layout],
            push_constant_ranges: &[],
        });
        let blur_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Gaussian blur pipeline layout"),
            bind_group_layouts: &[&post_blur_layout],
            push_constant_ranges: &[],
        });
        let composite_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("ACES composite pipeline layout"),
                bind_group_layouts: &[&composite_layout],
                push_constant_ranges: &[],
            });
        let bloom_threshold_pipeline = create_post_pipeline(
            &device,
            &threshold_shader,
            &threshold_layout,
            hdr_format,
            "HDR bloom threshold pipeline",
        );
        let bloom_blur_pipeline = create_post_pipeline(
            &device,
            &blur_shader,
            &blur_layout,
            hdr_format,
            "separable bloom blur pipeline",
        );
        let composite_pipeline = create_post_pipeline(
            &device,
            &composite_shader,
            &composite_pipeline_layout,
            format,
            "ACES surface composite pipeline",
        );
        let screenshot_composite_pipeline = create_post_pipeline(
            &device,
            &composite_shader,
            &composite_pipeline_layout,
            wgpu::TextureFormat::Rgba8Unorm,
            "ACES PNG screenshot composite pipeline",
        );
        let post_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("HDR bloom bilinear sampling"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let blur_horizontal_uniform =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("horizontal bloom kernel direction"),
                contents: bytemuck::cast_slice(&[1.0_f32, 0.0, 0.0, 0.0]),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let blur_vertical_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vertical bloom kernel direction"),
            contents: bytemuck::cast_slice(&[0.0_f32, 1.0, 0.0, 0.0]),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let composite_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("tonemap color-space and camera blur parameters"),
            contents: bytemuck::cast_slice(&[
                0.0_f32,
                f32::from(u8::from(format.is_srgb())),
                0.0,
                0.0,
            ]),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let screenshot_composite_uniform =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("PNG screenshot output color-space parameters"),
                contents: bytemuck::cast_slice(&[0.0_f32, 0.0, 0.0, 0.0]),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
        let info = adapter.get_info();
        let static_globe = build_static_globe_geometry();
        let ocean_index_count = static_globe.ocean_indices.len() as u32;
        let land_vertex_count = static_globe.land_vertices.len() as u32;
        let coast_vertex_count = static_globe.border_vertices.len() as u32;
        let cloud_index_count = static_globe.cloud_indices.len() as u32;
        let atmos_index_count = static_globe.atmos_indices.len() as u32;
        let city_instance_count = static_globe.city_instances.len() as u32;
        let satellite_instance_count = static_globe.satellite_instances.len() as u32;

        let ocean_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d ocean unit sphere"),
            contents: bytemuck::cast_slice(&static_globe.ocean_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let ocean_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d ocean unit sphere indices"),
            contents: bytemuck::cast_slice(&static_globe.ocean_indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let land_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("embedded Natural Earth 3d land mesh"),
            contents: bytemuck::cast_slice(&static_globe.land_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let coast_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Natural Earth 3d coastlines and graticules"),
            contents: bytemuck::cast_slice(&static_globe.border_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let cloud_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("procedural cloud and aurora sphere"),
            contents: bytemuck::cast_slice(&static_globe.cloud_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let cloud_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("procedural cloud sphere indices"),
            contents: bytemuck::cast_slice(&static_globe.cloud_indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let city_instance_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("static GPU city and demand light instances"),
            contents: bytemuck::cast_slice(&static_globe.city_instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let satellite_instance_buffer =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("static low-orbit satellite instances"),
                contents: bytemuck::cast_slice(&static_globe.satellite_instances),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let atmos_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d rayleigh atmosphere shell"),
            contents: bytemuck::cast_slice(&static_globe.atmos_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let atmos_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d rayleigh atmosphere indices"),
            contents: bytemuck::cast_slice(&static_globe.atmos_indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        Ok(Self {
            _instance: instance,
            surface,
            adapter,
            device,
            queue,
            config: surface_config,
            egui_renderer,
            starfield_pipeline,
            globe_tri_pipeline,
            hub_mesh_pipeline,
            globe_line_pipeline,
            cloud_pipeline,
            instance_pipeline,
            atmos_pipeline,
            map_bind_group,
            map_uniform_buffer: uniform_buffer,
            bloom_threshold_pipeline,
            bloom_blur_pipeline,
            composite_pipeline,
            screenshot_composite_pipeline,
            post_source_layout,
            post_blur_layout,
            composite_layout,
            post_sampler,
            blur_horizontal_uniform,
            blur_vertical_uniform,
            composite_uniform,
            screenshot_composite_uniform,
            scaled_map_target: None,
            render_scale: 1.0,
            ocean_vertex_buffer,
            ocean_index_buffer,
            ocean_index_count,
            land_vertex_buffer,
            land_vertex_count,
            coast_vertex_buffer,
            coast_vertex_count,
            cloud_vertex_buffer,
            cloud_index_buffer,
            cloud_index_count,
            city_instance_buffer,
            city_instance_count,
            satellite_instance_buffer,
            satellite_instance_count,
            atmos_vertex_buffer,
            atmos_index_buffer,
            atmos_index_count,
            api,
            adapter_name: info.name,
            camera: GlobeCamera::default(),
            bloom_intensity: 0.68,
            atmosphere_intensity: 0.34,
            star_density: 0.35,
            reduce_motion: false,
            simulation: Simulation::new(),
            overlay: MapOverlay::Overview,
            started_at: Instant::now(),
            screenshot_requested: false,
            screenshot_result: None,
        })
    }

    pub fn api(&self) -> GraphicsApi {
        self.api
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.device, &self.config);
    }

    pub fn set_vsync(&mut self, enabled: bool) {
        if let Some(mode) = choose_present_mode(
            &self.surface.get_capabilities(&self.adapter).present_modes,
            enabled,
        ) {
            self.config.present_mode = mode;
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn set_render_scale(&mut self, scale: f32) {
        let normalized = if scale.is_finite() {
            scale.clamp(0.5, 1.0)
        } else {
            1.0
        };
        if self.render_scale != normalized {
            self.render_scale = normalized;
            self.scaled_map_target = None;
        }
    }

    pub fn set_globe_visuals(
        &mut self,
        bloom_intensity: f32,
        atmosphere_intensity: f32,
        star_density: f32,
        reduce_motion: bool,
    ) {
        self.bloom_intensity = finite_clamp(bloom_intensity, 0.0, 1.5, 0.68);
        self.atmosphere_intensity = finite_clamp(atmosphere_intensity, 0.0, 0.8, 0.34);
        self.star_density = finite_clamp(star_density, 0.0, 1.0, 0.35);
        self.reduce_motion = reduce_motion;
        self.camera.set_reduce_motion(reduce_motion);
    }

    fn ensure_scaled_map_target(&mut self, size: [u32; 2]) {
        if self
            .scaled_map_target
            .as_ref()
            .is_some_and(|target| target.size == size)
        {
            return;
        }
        let bloom_size = [(size[0] / 2).max(1), (size[1] / 2).max(1)];
        let create_color_target = |label: &'static str, target_size: [u32; 2]| {
            self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: target_size[0],
                    height: target_size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let hdr_texture = create_color_target("scaled Rgba16Float HDR scene", size);
        let hdr_view = hdr_texture.create_view(&Default::default());
        let bright_texture = create_color_target("thresholded HDR bloom", bloom_size);
        let bright_view = bright_texture.create_view(&Default::default());
        let blur_texture = create_color_target("horizontal HDR bloom blur", bloom_size);
        let blur_view = blur_texture.create_view(&Default::default());
        let bloom_texture = create_color_target("vertical HDR bloom blur", bloom_size);
        let bloom_view = bloom_texture.create_view(&Default::default());
        let depth_texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("3d globe depth buffer"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_texture.create_view(&Default::default());
        let threshold_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("HDR bloom extraction source"),
            layout: &self.post_source_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                },
            ],
        });
        let blur_horizontal_bind_group =
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("horizontal bloom blur source"),
                layout: &self.post_blur_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&bright_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.blur_horizontal_uniform.as_entire_binding(),
                    },
                ],
            });
        let blur_vertical_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vertical bloom blur source"),
            layout: &self.post_blur_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&blur_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.blur_vertical_uniform.as_entire_binding(),
                },
            ],
        });
        let composite_bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("HDR final scene plus bloom"),
            layout: &self.composite_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&hdr_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&bloom_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.composite_uniform.as_entire_binding(),
                },
            ],
        });
        let screenshot_composite_bind_group =
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("HDR scene plus bloom to linear PNG"),
                layout: &self.composite_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&hdr_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&bloom_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.post_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.screenshot_composite_uniform.as_entire_binding(),
                    },
                ],
            });
        self.scaled_map_target = Some(ScaledMapTarget {
            _hdr_texture: hdr_texture,
            hdr_view,
            _depth_texture: depth_texture,
            depth_view,
            _bright_texture: bright_texture,
            bright_view,
            _blur_texture: blur_texture,
            blur_view,
            _bloom_texture: bloom_texture,
            bloom_view,
            threshold_bind_group,
            blur_horizontal_bind_group,
            blur_vertical_bind_group,
            composite_bind_group,
            screenshot_composite_bind_group,
            size,
        });
    }

    pub fn set_world(&mut self, simulation: &Simulation, overlay: MapOverlay) {
        self.simulation.clone_from(simulation);
        self.overlay = overlay;
    }

    pub fn focus_region(&mut self, id: RegionId, _size: [u32; 2]) {
        self.camera.focus_region(id);
    }

    pub fn reset_camera(&mut self, _size: [u32; 2]) {
        self.camera.reset();
    }

    pub fn advance_camera(&mut self, delta_seconds: f32) {
        self.camera.advance(delta_seconds);
    }

    pub fn set_auto_rotate(&mut self, enabled: bool) {
        self.camera.auto_rotate = enabled && !self.reduce_motion;
    }

    pub fn request_screenshot(&mut self) {
        self.screenshot_requested = true;
        self.screenshot_result = None;
    }

    pub fn take_screenshot_result(&mut self) -> Option<Result<PathBuf, String>> {
        self.screenshot_result.take()
    }

    pub fn handle_map_event(
        &mut self,
        event: &WindowEvent,
        size: [u32; 2],
        allow_interaction: bool,
    ) -> Option<RegionId> {
        self.camera.handle_event(event, size, allow_interaction)
    }

    pub fn hovered_node(&self, size: [u32; 2]) -> Option<RegionId> {
        self.camera.hovered_node(size)
    }

    pub fn cursor_location(&self, size: [u32; 2]) -> Option<(f64, f64)> {
        self.camera.cursor_location(size)
    }

    pub fn cursor_position(&self) -> (f64, f64) {
        self.camera.cursor_position()
    }

    pub fn take_click_location(&mut self) -> Option<(f64, f64)> {
        self.camera.take_click_location()
    }

    pub fn take_right_click_location(&mut self) -> Option<(f64, f64)> {
        self.camera.take_right_click_location()
    }

    pub fn node_labels(&self, size: [u32; 2]) -> Vec<MapNodeLabel> {
        self.camera.node_labels(&self.simulation, size)
    }

    pub fn info(&self) -> RendererInfo {
        let active_nodes = self.simulation.active_nodes() as u32;
        RendererInfo {
            api: self.api,
            adapter_name: self.adapter_name.clone(),
            present_mode: format!("{:?}", self.config.present_mode),
            draw_calls: 15,
            entity_count: active_nodes + self.city_instance_count + self.satellite_instance_count,
        }
    }

    pub fn render(
        &mut self,
        context: &egui::Context,
        _egui_state: &mut EguiWinitState,
        output: &egui::FullOutput,
    ) -> Result<Duration, wgpu::SurfaceError> {
        let start = Instant::now();
        let frame = self.surface.get_current_texture()?;
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("command center frame"),
            });
        let size = [self.config.width, self.config.height];
        let render_size = [
            (size[0] as f32 * self.render_scale).round().max(1.0) as u32,
            (size[1] as f32 * self.render_scale).round().max(1.0) as u32,
        ];
        self.ensure_scaled_map_target(render_size);
        let scaled_target = self
            .scaled_map_target
            .as_ref()
            .expect("scaled render target was created above");
        let map_view = &scaled_target.hdr_view;
        let depth_view = &scaled_target.depth_view;
        let traffic = (self.simulation.tokens_per_second() / 50_000.0).clamp(0.0, 4.0) as f32;
        let elapsed = if self.reduce_motion {
            0.0
        } else {
            self.started_at.elapsed().as_secs_f32()
        };
        let (view_proj, inv_view_proj, eye) = self.camera.view_proj_matrices(render_size);
        let sun_angle = if self.reduce_motion {
            0.6
        } else {
            elapsed * 0.04 + 0.6
        };
        let uniforms = GlobeUniforms {
            view_proj,
            inv_view_proj,
            camera_pos: [eye[0], eye[1], eye[2], 1.0],
            sun_dir: [sun_angle.cos(), 0.28, sun_angle.sin(), 0.0],
            params: [
                elapsed,
                self.overlay as u32 as f32,
                self.camera.motion_blur_strength(),
                f32::from(u8::from(self.config.format.is_srgb())),
            ],
            visual: [
                self.atmosphere_intensity,
                self.star_density,
                f32::from(u8::from(self.reduce_motion)),
                0.0,
            ],
        };
        self.queue
            .write_buffer(&self.map_uniform_buffer, 0, bytemuck::bytes_of(&uniforms));
        let post_params = [
            self.camera.motion_blur_strength(),
            f32::from(u8::from(self.config.format.is_srgb())),
            elapsed,
            self.bloom_intensity,
        ];
        self.queue.write_buffer(
            &self.composite_uniform,
            0,
            bytemuck::cast_slice(&post_params),
        );
        let screenshot_params = [post_params[0], 0.0, elapsed, 0.0];
        self.queue.write_buffer(
            &self.screenshot_composite_uniform,
            0,
            bytemuck::cast_slice(&screenshot_params),
        );
        let geometry =
            build_dynamic_globe_geometry(&self.simulation, self.overlay, elapsed, traffic);
        let dyn_meshes = (!geometry.meshes.is_empty()).then(|| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("3d globe dynamic hard-surface hub meshes"),
                    contents: bytemuck::cast_slice(&geometry.meshes),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        let dyn_lines = (!geometry.lines.is_empty()).then(|| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("3d globe dynamic cables and rings"),
                    contents: bytemuck::cast_slice(&geometry.lines),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        let dyn_instances = (!geometry.instances.is_empty()).then(|| {
            self.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("3d globe dynamic packet and spark instances"),
                    contents: bytemuck::cast_slice(&geometry.instances),
                    usage: wgpu::BufferUsages::VERTEX,
                })
        });
        for (id, delta) in &output.textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, delta);
        }
        let paint_jobs = context.tessellate(output.shapes.clone(), output.pixels_per_point);
        let screen = ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: output.pixels_per_point,
        };
        let callback_buffers = self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &paint_jobs,
            &screen,
        );

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("deep space starfield"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: map_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0015,
                            g: 0.0018,
                            b: 0.0030,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.map_bind_group, &[]);
            pass.set_pipeline(&self.starfield_pipeline);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("3d planet earth"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: map_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.map_bind_group, &[]);
            pass.set_pipeline(&self.globe_tri_pipeline);
            pass.set_vertex_buffer(0, self.ocean_vertex_buffer.slice(..));
            pass.set_index_buffer(self.ocean_index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.ocean_index_count, 0, 0..1);

            pass.set_vertex_buffer(0, self.land_vertex_buffer.slice(..));
            pass.draw(0..self.land_vertex_count, 0..1);

            pass.set_pipeline(&self.globe_line_pipeline);
            pass.set_vertex_buffer(0, self.coast_vertex_buffer.slice(..));
            pass.draw(0..self.coast_vertex_count, 0..1);

            if let Some(meshes) = &dyn_meshes {
                pass.set_pipeline(&self.hub_mesh_pipeline);
                pass.set_vertex_buffer(0, meshes.slice(..));
                pass.draw(0..geometry.meshes.len() as u32, 0..1);
            }

            if let Some(lines_buf) = &dyn_lines {
                pass.set_pipeline(&self.globe_line_pipeline);
                pass.set_vertex_buffer(0, lines_buf.slice(..));
                pass.draw(0..geometry.lines.len() as u32, 0..1);
            }

            pass.set_pipeline(&self.instance_pipeline);
            pass.set_vertex_buffer(0, self.city_instance_buffer.slice(..));
            pass.draw(0..6, 0..self.city_instance_count);
            pass.set_vertex_buffer(0, self.satellite_instance_buffer.slice(..));
            pass.draw(0..6, 0..self.satellite_instance_count);
            if let Some(instances) = &dyn_instances {
                pass.set_vertex_buffer(0, instances.slice(..));
                pass.draw(0..6, 0..geometry.instances.len() as u32);
            }

            pass.set_pipeline(&self.cloud_pipeline);
            pass.set_vertex_buffer(0, self.cloud_vertex_buffer.slice(..));
            pass.set_index_buffer(self.cloud_index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.cloud_index_count, 0, 0..1);

            pass.set_pipeline(&self.atmos_pipeline);
            pass.set_vertex_buffer(0, self.atmos_vertex_buffer.slice(..));
            pass.set_index_buffer(self.atmos_index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.atmos_index_count, 0, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("extract HDR emissive highlights"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scaled_target.bright_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.bloom_threshold_pipeline);
            pass.set_bind_group(0, &scaled_target.threshold_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("horizontal Gaussian bloom blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scaled_target.blur_view,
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
            pass.set_pipeline(&self.bloom_blur_pipeline);
            pass.set_bind_group(0, &scaled_target.blur_horizontal_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("vertical Gaussian bloom blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &scaled_target.bloom_view,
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
            pass.set_pipeline(&self.bloom_blur_pipeline);
            pass.set_bind_group(0, &scaled_target.blur_vertical_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ACES HDR bloom composite"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0015,
                            g: 0.0018,
                            b: 0.0030,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.composite_pipeline);
            pass.set_bind_group(0, &scaled_target.composite_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        let screenshot = if self.screenshot_requested {
            self.screenshot_requested = false;
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("HUD-free screenshot target"),
                size: wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let capture_view = texture.create_view(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("HUD-free HDR bloom screenshot composite"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &capture_view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.0015,
                                g: 0.0018,
                                b: 0.0030,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                });
                pass.set_pipeline(&self.screenshot_composite_pipeline);
                pass.set_bind_group(0, &scaled_target.screenshot_composite_bind_group, &[]);
                pass.draw(0..3, 0..1);
            }
            let unpadded_bytes_per_row = size[0] * 4;
            let padded_bytes_per_row = unpadded_bytes_per_row
                .div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
                * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screenshot readback buffer"),
                size: u64::from(padded_bytes_per_row) * u64::from(size[1]),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_bytes_per_row),
                        rows_per_image: Some(size[1]),
                    },
                },
                wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
            );
            Some((
                buffer,
                size,
                padded_bytes_per_row,
                wgpu::TextureFormat::Rgba8Unorm,
            ))
        } else {
            None
        };
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("command center egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            self.egui_renderer
                .render(&mut pass.forget_lifetime(), &paint_jobs, &screen);
        }

        self.queue
            .submit(std::iter::once(encoder.finish()).chain(callback_buffers));
        frame.present();
        if let Some((buffer, size, padded_bytes_per_row, format)) = screenshot {
            self.screenshot_result = Some(capture_png(
                &self.device,
                &buffer,
                size,
                padded_bytes_per_row,
                format,
            ));
        }
        for id in &output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }
        Ok(start.elapsed())
    }
}

fn capture_png(
    device: &wgpu::Device,
    buffer: &wgpu::Buffer,
    size: [u32; 2],
    padded_bytes_per_row: u32,
    format: wgpu::TextureFormat,
) -> Result<PathBuf, String> {
    let (red_index, blue_index) = match format {
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => (2, 0),
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => (0, 2),
        unsupported => {
            return Err(format!(
                "Screenshot capture does not support surface format {unsupported:?}."
            ));
        }
    };
    let slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    let _ = device.poll(wgpu::Maintain::Wait);
    receiver
        .recv()
        .map_err(|error| format!("Screenshot readback callback failed: {error}"))?
        .map_err(|error| format!("Screenshot GPU readback failed: {error}"))?;

    let mapped = slice.get_mapped_range();
    let mut pixels = Vec::with_capacity((size[0] * size[1] * 4) as usize);
    for row in 0..size[1] {
        let start = (row * padded_bytes_per_row) as usize;
        let row_data = &mapped[start..start + (size[0] * 4) as usize];
        for pixel in row_data.chunks_exact(4) {
            pixels.extend_from_slice(&[pixel[red_index], pixel[1], pixel[blue_index], pixel[3]]);
        }
    }
    drop(mapped);
    buffer.unmap();

    let screenshot_dir = crate::config::app_data_dir()
        .map_err(|error| format!("Could not resolve the application data directory: {error}"))?
        .join("screenshots");
    std::fs::create_dir_all(&screenshot_dir)
        .map_err(|error| format!("Could not create screenshot folder: {error}"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("System clock is before the UNIX epoch: {error}"))?
        .as_secs();
    let path = screenshot_dir.join(format!("neural-core-{stamp}.png"));
    let file = std::fs::File::create(&path)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))?;
    let mut encoder = png::Encoder::new(file, size[0], size[1]);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|error| format!("Could not encode screenshot header: {error}"))?;
    writer
        .write_image_data(&pixels)
        .map_err(|error| format!("Could not encode screenshot pixels: {error}"))?;
    Ok(path)
}

fn texture_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn sampler_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn uniform_layout_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn create_post_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    label: &'static str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

fn create_starfield_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("starfield backdrop pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

#[allow(clippy::too_many_arguments)]
fn create_globe_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    vertex_layout: &wgpu::VertexBufferLayout<'_>,
    format: wgpu::TextureFormat,
    topology: wgpu::PrimitiveTopology,
    cull_mode: Option<wgpu::Face>,
    depth_write_enabled: bool,
    blend: wgpu::BlendState,
    label: &'static str,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: std::slice::from_ref(vertex_layout),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            topology,
            cull_mode,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled,
            depth_compare: wgpu::CompareFunction::LessEqual,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

fn create_instance_pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    instance_layout: &wgpu::VertexBufferLayout<'_>,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("GPU procedural globe instance pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: std::slice::from_ref(instance_layout),
        },
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::OVER,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState {
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: false,
            depth_compare: wgpu::CompareFunction::LessEqual,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        multiview: None,
        cache: None,
    })
}

fn choose_present_mode(modes: &[wgpu::PresentMode], vsync: bool) -> Option<wgpu::PresentMode> {
    let desired = if vsync {
        wgpu::PresentMode::AutoVsync
    } else {
        wgpu::PresentMode::AutoNoVsync
    };
    modes
        .contains(&desired)
        .then_some(desired)
        .or_else(|| modes.first().copied())
}

fn finite_clamp(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use naga::{
        front::wgsl,
        valid::{Capabilities, ValidationFlags, Validator},
    };

    use crate::render::globe::{BLOOM_BLUR_SHADER, BLOOM_THRESHOLD_SHADER, COMPOSITE_SHADER};

    #[test]
    fn bloom_and_composite_shaders_are_valid() {
        for (label, source) in [
            ("threshold", BLOOM_THRESHOLD_SHADER),
            ("blur", BLOOM_BLUR_SHADER),
            ("composite", COMPOSITE_SHADER),
        ] {
            let module = wgsl::parse_str(source)
                .unwrap_or_else(|error| panic!("{label} WGSL: {}", error.emit_to_string(source)));
            Validator::new(ValidationFlags::all(), Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|error| panic!("{label} WGSL validation failed: {error:?}"));
        }
    }

    #[test]
    fn final_composite_only_encodes_non_srgb_targets() {
        assert!(wgpu::TextureFormat::Bgra8UnormSrgb.is_srgb());
        assert!(!wgpu::TextureFormat::Rgba8Unorm.is_srgb());
        assert!(COMPOSITE_SHADER.contains("if params.y < 0.5"));
        assert!(COMPOSITE_SHADER.contains("linear_to_srgb(col)"));
    }
}
