mod globe;
mod wgpu_backend;

pub mod dlss_bridge;
mod world_map;

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Result;
use egui::Context;
use egui_winit::State as EguiWinitState;
use winit::window::Window;

use crate::config::GraphicsApi;
use crate::sim::{RegionId, Simulation};

pub use world_map::{MapNodeLabel, MapOverlay, NodeHealth};

pub trait RenderBackend {
    fn resize(&mut self, width: u32, height: u32);
    fn set_vsync(&mut self, enabled: bool);
    fn set_render_scale(&mut self, scale: f32);
    fn set_globe_visuals(
        &mut self,
        bloom_intensity: f32,
        atmosphere_intensity: f32,
        star_density: f32,
        reduce_motion: bool,
    );
    fn set_world(&mut self, simulation: &Simulation, overlay: MapOverlay);
    fn focus_region(&mut self, id: RegionId, size: [u32; 2]);
    fn reset_camera(&mut self, size: [u32; 2]);
    fn advance_camera(&mut self, delta_seconds: f32);
    fn set_auto_rotate(&mut self, enabled: bool);
    fn request_screenshot(&mut self);
    fn take_screenshot_result(&mut self) -> Option<Result<PathBuf, String>>;
    fn handle_map_event(
        &mut self,
        event: &winit::event::WindowEvent,
        size: [u32; 2],
        allow_interaction: bool,
    ) -> Option<RegionId>;
    fn hovered_node(&self, size: [u32; 2]) -> Option<RegionId>;
    fn cursor_location(&self, size: [u32; 2]) -> Option<(f64, f64)>;
    fn cursor_position(&self) -> (f64, f64);
    fn take_click_location(&mut self) -> Option<(f64, f64)>;
    fn take_right_click_location(&mut self) -> Option<(f64, f64)>;
    fn node_labels(&self, size: [u32; 2]) -> Vec<MapNodeLabel>;
    fn info(&self) -> RendererInfo;
    fn render(
        &mut self,
        context: &Context,
        egui_state: &mut EguiWinitState,
        output: &egui::FullOutput,
    ) -> Result<Duration, wgpu::SurfaceError>;
}

#[derive(Clone, Debug)]
pub struct RendererInfo {
    pub api: GraphicsApi,
    pub adapter_name: String,
    pub present_mode: String,
    pub draw_calls: u32,
    pub entity_count: u32,
}

pub struct WgpuRenderer(wgpu_backend::WgpuBackend);

impl WgpuRenderer {
    pub async fn new(
        window: Arc<Window>,
        preference: GraphicsApi,
        vsync: bool,
    ) -> Result<(Self, GraphicsApi)> {
        let backend = wgpu_backend::WgpuBackend::new(window, preference, vsync).await?;
        let selected_api = backend.api();
        Ok((Self(backend), selected_api))
    }
}

impl RenderBackend for WgpuRenderer {
    fn resize(&mut self, width: u32, height: u32) {
        self.0.resize(width, height);
    }

    fn set_vsync(&mut self, enabled: bool) {
        self.0.set_vsync(enabled);
    }

    fn set_render_scale(&mut self, scale: f32) {
        self.0.set_render_scale(scale);
    }

    fn set_globe_visuals(
        &mut self,
        bloom_intensity: f32,
        atmosphere_intensity: f32,
        star_density: f32,
        reduce_motion: bool,
    ) {
        self.0.set_globe_visuals(
            bloom_intensity,
            atmosphere_intensity,
            star_density,
            reduce_motion,
        );
    }

    fn set_world(&mut self, simulation: &Simulation, overlay: MapOverlay) {
        self.0.set_world(simulation, overlay);
    }

    fn focus_region(&mut self, id: RegionId, size: [u32; 2]) {
        self.0.focus_region(id, size);
    }

    fn reset_camera(&mut self, size: [u32; 2]) {
        self.0.reset_camera(size);
    }

    fn advance_camera(&mut self, delta_seconds: f32) {
        self.0.advance_camera(delta_seconds);
    }

    fn set_auto_rotate(&mut self, enabled: bool) {
        self.0.set_auto_rotate(enabled);
    }

    fn request_screenshot(&mut self) {
        self.0.request_screenshot();
    }

    fn take_screenshot_result(&mut self) -> Option<Result<PathBuf, String>> {
        self.0.take_screenshot_result()
    }

    fn handle_map_event(
        &mut self,
        event: &winit::event::WindowEvent,
        size: [u32; 2],
        allow_interaction: bool,
    ) -> Option<RegionId> {
        self.0.handle_map_event(event, size, allow_interaction)
    }

    fn hovered_node(&self, size: [u32; 2]) -> Option<RegionId> {
        self.0.hovered_node(size)
    }

    fn cursor_location(&self, size: [u32; 2]) -> Option<(f64, f64)> {
        self.0.cursor_location(size)
    }

    fn cursor_position(&self) -> (f64, f64) {
        self.0.cursor_position()
    }

    fn take_click_location(&mut self) -> Option<(f64, f64)> {
        self.0.take_click_location()
    }

    fn take_right_click_location(&mut self) -> Option<(f64, f64)> {
        self.0.take_right_click_location()
    }

    fn node_labels(&self, size: [u32; 2]) -> Vec<MapNodeLabel> {
        self.0.node_labels(size)
    }

    fn info(&self) -> RendererInfo {
        self.0.info()
    }

    fn render(
        &mut self,
        context: &Context,
        egui_state: &mut EguiWinitState,
        output: &egui::FullOutput,
    ) -> Result<Duration, wgpu::SurfaceError> {
        self.0.render(context, egui_state, output)
    }
}
