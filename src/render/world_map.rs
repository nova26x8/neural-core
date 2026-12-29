#![allow(dead_code)]
use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use serde::Deserialize;
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
};

use crate::sim::{RegionId, Simulation};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum MapOverlay {
    #[default]
    Overview = 0,
    ThermalPower = 1,
    FiberLatency = 2,
    DemandHeatmap = 3,
    PowerGrid = 4,
    MarketShare = 5,
}

#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct MapVertex {
    position: [f32; 2],
    color: [f32; 4],
    along: f32,
    intensity: f32,
    feature: f32,
}

#[derive(Clone, Debug, Default)]
pub struct MapGeometry {
    pub fills: Vec<MapVertex>,
    pub borders: Vec<MapVertex>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeHealth {
    Locked,
    Healthy,
    Throttling,
    Overheating,
}

#[derive(Clone, Debug)]
pub struct MapNodeLabel {
    pub id: RegionId,
    pub screen_position: [f32; 2],
    pub site: &'static str,
    pub owned: bool,
    pub level: u8,
    pub health: NodeHealth,
    pub rival: Option<String>,
    pub color: [u8; 3],
}

#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct MapUniforms {
    pub resolution: [f32; 2],
    pub pan: [f32; 2],
    pub zoom: f32,
    pub time: f32,
    pub overlay: u32,
    pub traffic: f32,
}

#[derive(Clone, Debug)]
pub struct MapCamera {
    pan: [f32; 2],
    zoom: f32,
    target_pan: [f32; 2],
    target_zoom: f32,
    easing: bool,
    cursor: PhysicalPosition<f64>,
    dragging: bool,
    dragged: bool,
    drag_origin: PhysicalPosition<f64>,
    last_cursor: PhysicalPosition<f64>,
}

impl Default for MapCamera {
    fn default() -> Self {
        let center = PhysicalPosition::new(0.0, 0.0);
        Self {
            pan: [0.0, 0.0],
            zoom: 1.0,
            target_pan: [0.0, 0.0],
            target_zoom: 1.0,
            easing: false,
            cursor: center,
            dragging: false,
            dragged: false,
            drag_origin: center,
            last_cursor: center,
        }
    }
}

impl MapCamera {
    pub fn handle_event(
        &mut self,
        event: &WindowEvent,
        size: [u32; 2],
        allow_interaction: bool,
    ) -> Option<RegionId> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = *position;
                if self.dragging {
                    let delta_x = (position.x - self.last_cursor.x) as f32;
                    let delta_y = (position.y - self.last_cursor.y) as f32;
                    self.pan[0] += 2.0 * delta_x / size[0].max(1) as f32 / self.zoom;
                    self.pan[1] -= 2.0 * delta_y / size[1].max(1) as f32 / self.zoom;
                    self.target_pan = self.pan;
                    self.easing = false;
                    let total_distance =
                        (position.x - self.drag_origin.x).hypot(position.y - self.drag_origin.y);
                    self.dragged |= total_distance > 4.0;
                }
                self.last_cursor = *position;
                None
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed => {
                    if allow_interaction {
                        self.dragging = true;
                        self.dragged = false;
                        self.drag_origin = self.cursor;
                        self.last_cursor = self.cursor;
                    }
                    None
                }
                ElementState::Released => {
                    if !self.dragging {
                        return None;
                    }
                    let was_dragged = self.dragged;
                    self.dragging = false;
                    self.dragged = false;
                    (allow_interaction && !was_dragged)
                        .then(|| self.node_at(self.cursor, size))
                        .flatten()
                }
            },
            WindowEvent::MouseWheel { delta, .. } if allow_interaction => {
                let amount = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y as f64 * 80.0,
                    MouseScrollDelta::PixelDelta(position) => position.y,
                };
                self.zoom_at_cursor(amount as f32, self.cursor, size);
                None
            }
            _ => None,
        }
    }

    pub fn hovered_node(&self, size: [u32; 2]) -> Option<RegionId> {
        self.node_at(self.cursor, size)
    }

    pub fn node_labels(&self, simulation: &Simulation, size: [u32; 2]) -> Vec<MapNodeLabel> {
        let mut labels = simulation
            .nodes
            .iter()
            .flat_map(|node| {
                let health = if !node.owned {
                    NodeHealth::Locked
                } else if !node.operational || node.temperature_c >= 100.0 {
                    NodeHealth::Overheating
                } else if node.temperature_c >= 85.0 {
                    NodeHealth::Throttling
                } else {
                    NodeHealth::Healthy
                };
                markers_for_region(node.id)
                    .into_iter()
                    .map(move |marker| MapNodeLabel {
                        id: node.id,
                        screen_position: self.geo_to_screen(
                            marker.longitude,
                            marker.latitude,
                            size,
                        ),
                        site: marker.site,
                        owned: node.owned,
                        level: node.level.clamp(1, 10),
                        health,
                        rival: None,
                        color: match health {
                            NodeHealth::Locked => [105, 114, 130],
                            NodeHealth::Healthy => [124, 58, 237],
                            NodeHealth::Throttling => [245, 158, 11],
                            NodeHealth::Overheating => [239, 68, 68],
                        },
                    })
            })
            .collect::<Vec<_>>();
        for rival in simulation.rivals.iter().filter(|rival| rival.active) {
            for hub in rival.hubs.iter().filter(|hub| hub.operational) {
                let markers = markers_for_region(hub.region);
                let Some(marker) = markers.first() else {
                    continue;
                };
                let mut position = self.geo_to_screen(marker.longitude, marker.latitude, size);
                position[0] += 28.0;
                position[1] += 24.0;
                labels.push(MapNodeLabel {
                    id: hub.region,
                    screen_position: position,
                    site: marker.site,
                    owned: true,
                    level: hub.level,
                    health: NodeHealth::Healthy,
                    rival: Some(rival.name.clone()),
                    color: rival.color,
                });
            }
        }
        labels
    }

    pub fn uniforms(
        &self,
        size: [u32; 2],
        time: f32,
        overlay: MapOverlay,
        traffic: f32,
    ) -> MapUniforms {
        MapUniforms {
            resolution: [size[0].max(1) as f32, size[1].max(1) as f32],
            pan: self.pan,
            zoom: self.zoom,
            time,
            overlay: overlay as u32,
            traffic,
        }
    }

    fn zoom_at_cursor(&mut self, delta: f32, cursor: PhysicalPosition<f64>, size: [u32; 2]) {
        let clip = self.cursor_to_clip(cursor, size);
        let aspect_scale = size[1].max(1) as f32 / size[0].max(1) as f32;
        let world_before = [
            (clip[0] - self.pan[0]) / self.zoom / aspect_scale,
            (clip[1] - self.pan[1]) / self.zoom,
        ];
        let zoom_factor = (delta * 0.0015).exp();
        self.zoom = (self.zoom * zoom_factor).clamp(0.75, 5.0);
        self.pan = [
            clip[0] - world_before[0] * aspect_scale * self.zoom,
            clip[1] - world_before[1] * self.zoom,
        ];
        self.target_zoom = self.zoom;
        self.target_pan = self.pan;
        self.easing = false;
    }

    pub fn focus_region(&mut self, id: RegionId, size: [u32; 2]) {
        let spec = id.spec();
        let position = project_geo(spec.longitude, spec.latitude);
        self.target_zoom = 1.8;
        let aspect_scale = size[1].max(1) as f32 / size[0].max(1) as f32;
        self.target_pan = [
            -position[0] * aspect_scale * self.target_zoom,
            -position[1] * self.target_zoom,
        ];
        self.easing = true;
    }

    pub fn reset(&mut self, size: [u32; 2]) {
        self.focus_region(RegionId::TokyoHq, size);
    }

    pub fn advance(&mut self, delta_seconds: f32) {
        if !self.easing {
            return;
        }
        let smoothing = 1.0 - (-8.0 * delta_seconds.max(0.0)).exp();
        for axis in 0..2 {
            self.pan[axis] += (self.target_pan[axis] - self.pan[axis]) * smoothing;
        }
        self.zoom += (self.target_zoom - self.zoom) * smoothing;
        if (self.pan[0] - self.target_pan[0]).abs() < 0.0005
            && (self.pan[1] - self.target_pan[1]).abs() < 0.0005
            && (self.zoom - self.target_zoom).abs() < 0.0005
        {
            self.pan = self.target_pan;
            self.zoom = self.target_zoom;
            self.easing = false;
        }
    }

    fn node_at(&self, cursor: PhysicalPosition<f64>, size: [u32; 2]) -> Option<RegionId> {
        let clip = self.cursor_to_clip(cursor, size);
        let aspect_scale = size[1].max(1) as f32 / size[0].max(1) as f32;
        let world = [
            (clip[0] - self.pan[0]) / self.zoom / aspect_scale,
            (clip[1] - self.pan[1]) / self.zoom,
        ];
        RegionId::ALL
            .into_iter()
            .flat_map(|id| {
                markers_for_region(id)
                    .into_iter()
                    .filter_map(move |marker| {
                        let [x, y] = project_geo(marker.longitude, marker.latitude);
                        let dx = (world[0] - x) * self.zoom * size[1] as f32 * 0.5;
                        let dy = (world[1] - y) * self.zoom * size[1] as f32 * 0.5;
                        let distance = dx.hypot(dy);
                        (distance <= 20.0).then_some((id, distance))
                    })
            })
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(id, _)| id)
    }

    fn geo_to_screen(&self, longitude: f32, latitude: f32, size: [u32; 2]) -> [f32; 2] {
        let projected = project_geo(longitude, latitude);
        let aspect_scale = size[1].max(1) as f32 / size[0].max(1) as f32;
        let clip_x = projected[0] * aspect_scale * self.zoom + self.pan[0];
        let clip_y = projected[1] * self.zoom + self.pan[1];
        [
            (clip_x + 1.0) * 0.5 * size[0] as f32,
            (1.0 - clip_y) * 0.5 * size[1] as f32,
        ]
    }

    fn cursor_to_clip(&self, cursor: PhysicalPosition<f64>, size: [u32; 2]) -> [f32; 2] {
        [
            (cursor.x as f32 / size[0].max(1) as f32) * 2.0 - 1.0,
            1.0 - (cursor.y as f32 / size[1].max(1) as f32) * 2.0,
        ]
    }
}

pub const MAP_SHADER: &str = r#"
struct MapUniforms {
    resolution: vec2<f32>,
    pan: vec2<f32>,
    zoom: f32,
    time: f32,
    overlay: u32,
    traffic: f32,
};

@group(0) @binding(0)
var<uniform> uniforms: MapUniforms;

struct VertexInput {
    @location(0) position: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) along: f32,
    @location(3) intensity: f32,
    @location(4) feature: f32,
};

struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) along: f32,
    @location(2) intensity: f32,
    @location(3) feature: f32,
    @location(4) map_position: vec2<f32>,
};

@vertex
fn vs_main(input: VertexInput) -> VertexOutput {
    var output: VertexOutput;
    let aspect_corrected = vec2<f32>(
        input.position.x * uniforms.resolution.y / uniforms.resolution.x,
        input.position.y
    );
    let clip = aspect_corrected * uniforms.zoom + uniforms.pan;
    output.position = vec4<f32>(clip, 0.0, 1.0);
    output.color = input.color;
    output.along = input.along;
    output.intensity = input.intensity;
    output.feature = input.feature;
    output.map_position = input.position;
    return output;
}

@fragment
fn fs_main(input: VertexOutput) -> @location(0) vec4<f32> {
    var color = input.color.rgb;
    var alpha = input.color.a;

    if input.feature > 4.5 && input.feature < 5.5 {
        let cell = floor(input.map_position * vec2<f32>(170.0, 86.0));
        let star_hash = fract(sin(dot(cell, vec2<f32>(127.1, 311.7))) * 43758.5453);
        let twinkle = 0.5 + 0.5 * sin(uniforms.time * 1.7 + star_hash * 20.0);
        let star = smoothstep(0.997, 1.0, star_hash) * twinkle;
        let vignette = smoothstep(0.4, 1.5, length(input.map_position));
        color += vec3<f32>(0.20, 0.28, 0.42) * star * (1.0 - vignette * 0.65);
    } else if input.feature > 0.5 && input.feature < 1.5 {
        let packet_phase = fract(input.along * 10.0 - uniforms.time * (0.7 + uniforms.traffic));
        let packet = 1.0 - smoothstep(0.0, 0.075, abs(packet_phase - 0.5));
        color = mix(color, vec3<f32>(0.016, 0.64, 0.855), packet * 0.92);
        if uniforms.overlay == 2u {
            color = mix(color, vec3<f32>(0.016, 0.64, 0.855), 0.85);
        } else if uniforms.overlay == 3u {
            color = mix(
                vec3<f32>(0.08, 0.83, 0.91),
                vec3<f32>(0.94, 0.18, 0.15),
                clamp(input.intensity, 0.0, 1.0)
            );
        }
    } else if input.feature > 3.5 && input.feature < 4.5 {
        let dash = step(0.48, fract(input.along * 25.0));
        color = vec3<f32>(0.12, 0.17, 0.24);
        alpha *= dash * 0.62;
    } else if input.feature > 1.5 && input.feature < 2.5 {
        if uniforms.overlay == 1u {
            color = mix(vec3<f32>(0.016, 0.64, 0.855), vec3<f32>(0.88, 0.045, 0.008), input.intensity);
        } else if uniforms.overlay == 4u {
            color = mix(
                vec3<f32>(0.08, 0.83, 0.35),
                vec3<f32>(0.94, 0.12, 0.08),
                input.intensity
            );
        } else if uniforms.overlay == 5u {
            color = mix(
                vec3<f32>(0.02, 0.09, 0.12),
                vec3<f32>(0.63, 0.33, 0.98),
                input.intensity
            );
        } else {
            let pulse = 0.72 + 0.28 * sin(uniforms.time * 2.2 + input.along * 6.28318);
            color *= pulse;
        }
    } else if input.feature > 2.5 && input.feature < 3.5 {
        if uniforms.overlay == 3u {
            alpha = min(1.0, alpha * 1.8);
        } else {
            alpha *= 0.72;
        }
    } else if input.feature > 5.5 {
        let wave = 0.5 + 0.5 * sin(uniforms.time * 0.7 + input.along * 6.28318);
        color = mix(vec3<f32>(0.08, 0.25, 0.42), vec3<f32>(0.95, 0.18, 0.04), input.intensity);
        alpha *= 0.09 + wave * 0.10;
    } else if input.feature < 0.5 {
        let longitude = input.map_position.x / 0.92 * 3.14159265;
        let latitude = input.map_position.y / 0.70 * 1.57079633;
        let sunlight = cos(latitude) * cos(longitude - uniforms.time * 0.015);
        let day_factor = smoothstep(-0.18, 0.16, sunlight);
        color *= mix(0.42, 1.0, day_factor);
        let terminator = 1.0 - smoothstep(0.0, 0.045, abs(sunlight));
        color = mix(color, vec3<f32>(0.04, 0.22, 0.34), terminator * 0.55);
        if uniforms.overlay == 2u {
            color *= 0.52;
        }
    }

    return vec4<f32>(color, alpha);
}
"#;

const EMBEDDED_LAND: &str = include_str!("assets/ne_50m_land.geojson");

#[derive(Deserialize)]
struct NaturalEarthCollection {
    features: Vec<NaturalEarthFeature>,
}

#[derive(Deserialize)]
struct NaturalEarthFeature {
    geometry: NaturalEarthGeometry,
}

#[derive(Deserialize)]
#[serde(tag = "type", content = "coordinates")]
enum NaturalEarthGeometry {
    Polygon(Vec<Vec<[f64; 2]>>),
    MultiPolygon(Vec<Vec<Vec<[f64; 2]>>>),
}

#[derive(Clone, Copy)]
struct MapMarker {
    longitude: f32,
    latitude: f32,
    site: &'static str,
}

fn markers_for_region(id: RegionId) -> Vec<MapMarker> {
    if id == RegionId::NorthAmerica {
        return vec![
            MapMarker {
                longitude: -122.33,
                latitude: 47.61,
                site: "West",
            },
            MapMarker {
                longitude: -74.0,
                latitude: 40.71,
                site: "East",
            },
        ];
    }
    let spec = id.spec();
    vec![MapMarker {
        longitude: spec.longitude,
        latitude: spec.latitude,
        site: "",
    }]
}

pub fn build_static_geometry() -> MapGeometry {
    static LAND: OnceLock<MapGeometry> = OnceLock::new();
    LAND.get_or_init(build_land_geometry).clone()
}

#[cfg(test)]
fn build_geometry(simulation: &Simulation) -> MapGeometry {
    build_geometry_with_overlay(simulation, MapOverlay::Overview)
}

pub fn build_geometry_with_overlay(simulation: &Simulation, overlay: MapOverlay) -> MapGeometry {
    let mut geometry = MapGeometry::default();
    for node in simulation.nodes.iter().filter(|node| {
        node.owned && node.weather_remaining_seconds > 0.0 && node.weather_delta_c > 0.0
    }) {
        let spec = node.id.spec();
        add_circle(
            &mut geometry.fills,
            project_geo(spec.longitude, spec.latitude),
            0.075,
            [0.9, 0.12, 0.025, 0.5],
            node.weather_remaining_seconds / 180.0,
            6.0,
            node.weather_delta_c / 15.0,
        );
    }
    for (longitude, latitude) in DEMAND_CENTERS {
        let position = project_geo(longitude, latitude);
        add_circle(
            &mut geometry.fills,
            position,
            0.007,
            [0.92, 0.30, 0.004, 0.17],
            0.0,
            3.0,
            0.0,
        );
        add_circle(
            &mut geometry.fills,
            position,
            0.0028,
            [0.92, 0.30, 0.004, 0.92],
            0.0,
            3.0,
            0.0,
        );
    }

    let hq = RegionId::TokyoHq.spec();
    for node in simulation
        .nodes
        .iter()
        .filter(|node| node.id != RegionId::TokyoHq)
    {
        for marker in markers_for_region(node.id) {
            add_cable(
                &mut geometry.fills,
                [hq.longitude, hq.latitude],
                [marker.longitude, marker.latitude],
                node.owned && node.uplinks > 0,
                simulation.latency_ms() / 250.0,
            );
        }
    }
    for cable in &simulation.subsea_cables {
        let source = cable.source.spec();
        let destination = cable.destination.spec();
        add_cable(
            &mut geometry.fills,
            [source.longitude, source.latitude],
            [destination.longitude, destination.latitude],
            true,
            simulation.latency_ms() / 250.0,
        );
    }

    for node in &simulation.nodes {
        for marker in markers_for_region(node.id) {
            let position = project_geo(marker.longitude, marker.latitude);
            let color = if !node.owned {
                [0.10, 0.13, 0.19, 0.72]
            } else if !node.operational || node.temperature_c >= 100.0 {
                [0.86, 0.058, 0.058, 0.92]
            } else if node.temperature_c >= 85.0 {
                [0.92, 0.30, 0.004, 0.94]
            } else {
                [0.20, 0.041, 0.83, 0.94]
            };
            let stats = simulation.node_stats(node.id);
            let total_tokens = simulation.tokens_per_second().max(1.0);
            let intensity = match overlay {
                MapOverlay::ThermalPower => node.temperature_c / 100.0,
                MapOverlay::PowerGrid => stats.power_load_percent / 150.0,
                MapOverlay::FiberLatency => stats.latency_ms / 250.0,
                MapOverlay::MarketShare => stats.tokens_per_second as f32 / total_tokens as f32,
                MapOverlay::Overview | MapOverlay::DemandHeatmap => node.temperature_c / 100.0,
            };
            let level_scale = if node.owned {
                node.level.clamp(1, 10) as f32 / 10.0
            } else {
                0.0
            };
            add_circle(
                &mut geometry.fills,
                position,
                0.025 + level_scale * 0.015,
                [
                    color[0],
                    color[1],
                    color[2],
                    if node.owned {
                        0.08 + level_scale * 0.10
                    } else {
                        0.045
                    },
                ],
                0.0,
                2.0,
                intensity,
            );
            let ring_count = if node.owned {
                node.level.clamp(1, 10)
            } else {
                2
            };
            for ring in 0..ring_count {
                add_ring(
                    &mut geometry.fills,
                    position,
                    0.012 + ring as f32 * 0.006,
                    0.0018,
                    color,
                    2.0,
                    intensity,
                );
            }
            add_circle(
                &mut geometry.fills,
                position,
                if node.owned { 0.0048 } else { 0.0038 },
                color,
                0.0,
                2.0,
                intensity,
            );
        }
    }

    geometry
}

fn build_land_geometry() -> MapGeometry {
    let data: NaturalEarthCollection =
        serde_json::from_str(EMBEDDED_LAND).expect("embedded Natural Earth map data is valid");
    let mut geometry = MapGeometry::default();
    let ocean = [0.002, 0.003, 0.007, 1.0];
    push_triangle(
        &mut geometry.fills,
        map_vertex([-1.0, -1.0], ocean, 0.0, 0.0, 5.0),
        map_vertex([1.0, -1.0], ocean, 0.0, 0.0, 5.0),
        map_vertex([1.0, 1.0], ocean, 0.0, 0.0, 5.0),
    );
    push_triangle(
        &mut geometry.fills,
        map_vertex([-1.0, -1.0], ocean, 0.0, 0.0, 5.0),
        map_vertex([1.0, 1.0], ocean, 0.0, 0.0, 5.0),
        map_vertex([-1.0, 1.0], ocean, 0.0, 0.0, 5.0),
    );
    for feature in data.features {
        match feature.geometry {
            NaturalEarthGeometry::Polygon(rings) => add_geo_polygon(&mut geometry, &rings),
            NaturalEarthGeometry::MultiPolygon(polygons) => {
                for rings in polygons {
                    add_geo_polygon(&mut geometry, &rings);
                }
            }
        }
    }
    add_graticules(&mut geometry.borders);
    geometry
}

fn add_geo_polygon(geometry: &mut MapGeometry, rings: &[Vec<[f64; 2]>]) {
    if rings.is_empty() {
        return;
    }
    let mut coordinates = Vec::new();
    let mut holes = Vec::new();
    let mut clean_rings = Vec::new();
    for (index, ring) in rings.iter().enumerate() {
        let points = clean_ring(ring);
        if points.len() < 3 {
            continue;
        }
        if index > 0 {
            holes.push(coordinates.len() / 2);
        }
        for [longitude, latitude] in &points {
            let position = project_geo(*longitude as f32, *latitude as f32);
            coordinates.extend([position[0] as f64, position[1] as f64]);
        }
        clean_rings.push(points);
    }
    if clean_rings.is_empty() || clean_rings[0].len() < 3 {
        return;
    }
    let triangles = earcutr::earcut(&coordinates, &holes, 2)
        .expect("embedded Natural Earth polygons can be triangulated");
    let land = [0.0056, 0.0091, 0.0203, 1.0];
    for triangle in triangles.chunks_exact(3) {
        for index in triangle {
            let point = [
                coordinates[index * 2] as f32,
                coordinates[index * 2 + 1] as f32,
            ];
            geometry.fills.push(map_vertex(point, land, 0.0, 0.0, 0.0));
        }
    }
    let coast = [0.019, 0.032, 0.055, 0.92];
    for ring in clean_rings {
        for index in 0..ring.len() {
            let first = ring[index];
            let second = ring[(index + 1) % ring.len()];
            geometry.borders.push(map_vertex(
                project_geo(first[0] as f32, first[1] as f32),
                coast,
                0.0,
                0.0,
                0.0,
            ));
            geometry.borders.push(map_vertex(
                project_geo(second[0] as f32, second[1] as f32),
                coast,
                0.0,
                0.0,
                0.0,
            ));
        }
    }
}

fn clean_ring(ring: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let mut points = ring.to_vec();
    if points.first() == points.last() {
        points.pop();
    }
    points.dedup();
    points
}

fn add_graticules(vertices: &mut Vec<MapVertex>) {
    let color = [0.008, 0.012, 0.020, 0.72];
    for latitude in (-60..=60).step_by(30) {
        add_geo_line(
            vertices,
            (-180..=180)
                .step_by(4)
                .map(|longitude| project_geo(longitude as f32, latitude as f32)),
            color,
        );
    }
    for longitude in (-150..=180).step_by(30) {
        add_geo_line(
            vertices,
            (-80..=80)
                .step_by(4)
                .map(|latitude| project_geo(longitude as f32, latitude as f32)),
            color,
        );
    }
}

fn add_geo_line(
    vertices: &mut Vec<MapVertex>,
    points: impl Iterator<Item = [f32; 2]>,
    color: [f32; 4],
) {
    let mut points = points.peekable();
    let Some(mut previous) = points.next() else {
        return;
    };
    for current in points {
        vertices.push(map_vertex(previous, color, 0.0, 0.0, 0.0));
        vertices.push(map_vertex(current, color, 0.0, 0.0, 0.0));
        previous = current;
    }
}

fn project_geo(longitude: f32, latitude: f32) -> [f32; 2] {
    [longitude / 180.0 * 0.92, latitude / 90.0 * 0.70]
}

fn add_cable(
    vertices: &mut Vec<MapVertex>,
    start_geo: [f32; 2],
    end_geo: [f32; 2],
    active: bool,
    latency_intensity: f32,
) {
    let start = project_geo(start_geo[0], start_geo[1]);
    let mut end_longitude = end_geo[0];
    if (start_geo[0] - end_longitude).abs() > 180.0 {
        end_longitude += if end_longitude < start_geo[0] {
            360.0
        } else {
            -360.0
        };
    }
    let end = project_geo(end_longitude, end_geo[1]);
    let bend = 0.08 + ((start[0] - end[0]).abs() * 0.055).min(0.14);
    let control = [(start[0] + end[0]) * 0.5, (start[1] + end[1]) * 0.5 + bend];
    let segment_count = 28;
    let mut previous = start;
    for index in 1..=segment_count {
        let t = index as f32 / segment_count as f32;
        let one_minus_t = 1.0 - t;
        let raw_x = one_minus_t * one_minus_t * start[0]
            + 2.0 * one_minus_t * t * control[0]
            + t * t * end[0];
        let current = [
            wrap_projected_longitude(raw_x),
            one_minus_t * one_minus_t * start[1]
                + 2.0 * one_minus_t * t * control[1]
                + t * t * end[1],
        ];
        if (current[0] - previous[0]).abs() > 0.92 {
            previous = current;
            continue;
        }
        let dx = current[0] - previous[0];
        let dy = current[1] - previous[1];
        let length = dx.hypot(dy).max(0.0001);
        let half_width = 0.0015;
        let normal = [-dy / length * half_width, dx / length * half_width];
        let tint = if active {
            [0.003, 0.08, 0.12, 0.90]
        } else {
            [0.10, 0.14, 0.20, 0.64]
        };
        let feature = if active { 1.0 } else { 4.0 };
        let a = [previous[0] + normal[0], previous[1] + normal[1]];
        let b = [previous[0] - normal[0], previous[1] - normal[1]];
        let c = [current[0] + normal[0], current[1] + normal[1]];
        let d = [current[0] - normal[0], current[1] - normal[1]];
        push_triangle(
            vertices,
            map_vertex(
                a,
                tint,
                t - 1.0 / segment_count as f32,
                latency_intensity,
                feature,
            ),
            map_vertex(
                b,
                tint,
                t - 1.0 / segment_count as f32,
                latency_intensity,
                feature,
            ),
            map_vertex(c, tint, t, latency_intensity, feature),
        );
        push_triangle(
            vertices,
            map_vertex(c, tint, t, latency_intensity, feature),
            map_vertex(
                b,
                tint,
                t - 1.0 / segment_count as f32,
                latency_intensity,
                feature,
            ),
            map_vertex(d, tint, t, latency_intensity, feature),
        );
        previous = current;
    }
}

fn wrap_projected_longitude(longitude: f32) -> f32 {
    let world_width = 1.84;
    (longitude + 0.92).rem_euclid(world_width) - 0.92
}

fn add_ring(
    vertices: &mut Vec<MapVertex>,
    center: [f32; 2],
    radius: f32,
    thickness: f32,
    color: [f32; 4],
    feature: f32,
    intensity: f32,
) {
    let steps = 32;
    for index in 0..steps {
        let first_angle = index as f32 / steps as f32 * std::f32::consts::TAU;
        let second_angle = (index + 1) as f32 / steps as f32 * std::f32::consts::TAU;
        let inner = radius - thickness * 0.5;
        let outer = radius + thickness * 0.5;
        let a = [
            center[0] + first_angle.cos() * inner,
            center[1] + first_angle.sin() * inner,
        ];
        let b = [
            center[0] + first_angle.cos() * outer,
            center[1] + first_angle.sin() * outer,
        ];
        let c = [
            center[0] + second_angle.cos() * outer,
            center[1] + second_angle.sin() * outer,
        ];
        let d = [
            center[0] + second_angle.cos() * inner,
            center[1] + second_angle.sin() * inner,
        ];
        push_triangle(
            vertices,
            map_vertex(
                a,
                color,
                first_angle / std::f32::consts::TAU,
                intensity,
                feature,
            ),
            map_vertex(
                b,
                color,
                first_angle / std::f32::consts::TAU,
                intensity,
                feature,
            ),
            map_vertex(
                c,
                color,
                second_angle / std::f32::consts::TAU,
                intensity,
                feature,
            ),
        );
        push_triangle(
            vertices,
            map_vertex(
                a,
                color,
                first_angle / std::f32::consts::TAU,
                intensity,
                feature,
            ),
            map_vertex(
                c,
                color,
                second_angle / std::f32::consts::TAU,
                intensity,
                feature,
            ),
            map_vertex(
                d,
                color,
                second_angle / std::f32::consts::TAU,
                intensity,
                feature,
            ),
        );
    }
}

fn add_circle(
    vertices: &mut Vec<MapVertex>,
    center: [f32; 2],
    radius: f32,
    color: [f32; 4],
    along: f32,
    feature: f32,
    intensity: f32,
) {
    let steps = 24;
    for index in 0..steps {
        let first_angle = index as f32 / steps as f32 * std::f32::consts::TAU;
        let second_angle = (index + 1) as f32 / steps as f32 * std::f32::consts::TAU;
        let first = [
            center[0] + first_angle.cos() * radius,
            center[1] + first_angle.sin() * radius,
        ];
        let second = [
            center[0] + second_angle.cos() * radius,
            center[1] + second_angle.sin() * radius,
        ];
        push_triangle(
            vertices,
            map_vertex(center, color, along, intensity, feature),
            map_vertex(first, color, along, intensity, feature),
            map_vertex(second, color, along, intensity, feature),
        );
    }
}

fn push_triangle(vertices: &mut Vec<MapVertex>, a: MapVertex, b: MapVertex, c: MapVertex) {
    vertices.extend([a, b, c]);
}

fn map_vertex(
    position: [f32; 2],
    color: [f32; 4],
    along: f32,
    intensity: f32,
    feature: f32,
) -> MapVertex {
    MapVertex {
        position,
        color,
        along,
        intensity,
        feature,
    }
}

const DEMAND_CENTERS: [(f32, f32); 28] = [
    (-122.3, 47.6),
    (-74.0, 40.7),
    (-99.1, 19.4),
    (-46.6, -23.5),
    (-58.4, -34.6),
    (-0.1, 51.5),
    (8.7, 50.1),
    (2.3, 48.9),
    (37.6, 55.7),
    (28.0, -26.2),
    (3.4, 6.5),
    (31.2, 30.0),
    (139.7, 35.7),
    (121.5, 31.2),
    (116.4, 39.9),
    (103.8, 1.3),
    (72.9, 19.1),
    (77.2, 28.6),
    (151.2, -33.9),
    (144.9, -37.8),
    (18.4, -33.9),
    (-3.7, 40.4),
    (12.5, 41.9),
    (4.9, 52.4),
    (-123.1, 49.3),
    (-79.4, 43.7),
    (126.9, 37.6),
    (114.2, 22.3),
];

#[cfg(test)]
mod tests {
    use super::{build_geometry, build_static_geometry, MapCamera, NodeHealth, MAP_SHADER};
    use crate::sim::{RegionId, Simulation};
    use naga::{
        front::wgsl,
        valid::{Capabilities, ValidationFlags, Validator},
    };
    use winit::dpi::PhysicalPosition;

    #[test]
    fn map_pulse_shader_is_valid() {
        let module = wgsl::parse_str(MAP_SHADER)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(MAP_SHADER)));
        Validator::new(ValidationFlags::all(), Capabilities::all())
            .validate(&module)
            .expect("map WGSL is valid");
    }

    #[test]
    fn embedded_natural_earth_geometry_has_detailed_land_and_coasts() {
        let map = build_static_geometry();
        assert!(map.fills.len() > 100_000);
        assert!(map.borders.len() > 100_000);
    }

    #[test]
    fn geometry_contains_all_hubs_demand_and_locked_cables() {
        let geometry = build_geometry(&Simulation::new());
        assert!(geometry.fills.len() > 4_000);
        assert!(geometry
            .fills
            .iter()
            .any(|vertex| (vertex.feature - 4.0).abs() < f32::EPSILON));
        assert!(geometry
            .fills
            .iter()
            .any(|vertex| (vertex.feature - 2.0).abs() < f32::EPSILON));
    }

    #[test]
    fn map_labels_track_camera_and_show_both_north_american_coasts() {
        let simulation = Simulation::new();
        let mut camera = MapCamera::default();
        let size = [1440, 900];
        let labels = camera.node_labels(&simulation, size);
        assert_eq!(
            labels.iter().filter(|label| label.rival.is_none()).count(),
            RegionId::ALL.len() + 1
        );
        assert_eq!(
            labels.iter().filter(|label| label.rival.is_some()).count(),
            10
        );
        assert!(labels
            .iter()
            .any(|label| label.id == RegionId::TokyoHq && label.health == NodeHealth::Healthy));
        assert!(labels.iter().any(|label| {
            label.id == RegionId::NorthAmerica
                && label.site == "East"
                && label.health == NodeHealth::Locked
        }));
        let east_position = labels
            .iter()
            .find(|label| label.id == RegionId::NorthAmerica && label.site == "East")
            .expect("North American east coast marker exists")
            .screen_position;
        let east_coast_pointer =
            PhysicalPosition::new(east_position[0] as f64, east_position[1] as f64);
        assert_eq!(
            camera.node_at(east_coast_pointer, size),
            Some(RegionId::NorthAmerica)
        );
        let east_coast = labels
            .iter()
            .find(|label| label.id == RegionId::NorthAmerica && label.site == "East")
            .expect("North American east coast marker exists")
            .screen_position;
        let tokyo_position = labels
            .iter()
            .find(|label| label.id == RegionId::TokyoHq)
            .expect("Tokyo HQ marker exists")
            .screen_position;
        let pointer = PhysicalPosition::new(tokyo_position[0] as f64, tokyo_position[1] as f64);
        camera.zoom_at_cursor(260.0, pointer, size);
        let zoomed = camera.node_labels(&simulation, size);
        let east_coast_after_zoom = zoomed
            .iter()
            .find(|label| label.id == RegionId::NorthAmerica && label.site == "East")
            .expect("North American east coast marker remains visible")
            .screen_position;
        assert_ne!(east_coast, east_coast_after_zoom);
    }

    #[test]
    fn cable_geometry_changes_from_dashed_to_pulsing_when_a_hub_unlocks() {
        let mut simulation = Simulation::new();
        simulation.credits = 10_000.0;
        let before = build_geometry(&simulation);
        assert!(before.fills.iter().any(|vertex| vertex.feature == 4.0));
        simulation
            .unlock(RegionId::NorthAmerica)
            .expect("North America unlocks with enough credits");
        let after = build_geometry(&simulation);
        assert!(after.fills.iter().any(|vertex| vertex.feature == 1.0));
    }

    #[test]
    fn map_click_hits_the_tokyo_hq() {
        let mut camera = MapCamera::default();
        let size = [1440, 900];
        let tokyo_position = camera
            .node_labels(&Simulation::new(), size)
            .into_iter()
            .find(|label| label.id == RegionId::TokyoHq)
            .expect("Tokyo HQ marker exists")
            .screen_position;
        let position = PhysicalPosition::new(tokyo_position[0] as f64, tokyo_position[1] as f64);
        camera.cursor = position;
        assert_eq!(camera.node_at(position, size), Some(RegionId::TokyoHq));
    }

    #[test]
    fn cursor_centered_zoom_keeps_hub_under_pointer() {
        let mut camera = MapCamera::default();
        let size = [1440, 900];
        let tokyo_position = camera
            .node_labels(&Simulation::new(), size)
            .into_iter()
            .find(|label| label.id == RegionId::TokyoHq)
            .expect("Tokyo HQ marker exists")
            .screen_position;
        let position = PhysicalPosition::new(tokyo_position[0] as f64, tokyo_position[1] as f64);
        camera.zoom_at_cursor(260.0, position, size);

        assert_eq!(camera.node_at(position, size), Some(RegionId::TokyoHq));
    }
}
