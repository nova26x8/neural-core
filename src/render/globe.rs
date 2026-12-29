use std::sync::OnceLock;

use bytemuck::{Pod, Zeroable};
use serde::Deserialize;
use winit::{
    dpi::PhysicalPosition,
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
};

use crate::{
    render::world_map::{MapNodeLabel, MapOverlay, NodeHealth},
    sim::{RegionId, Simulation},
};

const EMBEDDED_LAND: &str = include_str!("assets/ne_50m_land.geojson");

pub const MIN_CAMERA_DISTANCE: f32 = 1.35;
pub const MAX_CAMERA_DISTANCE: f32 = 3.80;
pub const DEFAULT_CAMERA_DISTANCE: f32 = 2.55;

#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct GlobeVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 4],
    pub along: f32,
    pub intensity: f32,
    pub feature: f32,
    pub _pad: f32,
}

#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct InstanceData {
    pub world_pos: [f32; 3],
    pub kind: f32, // 0=city_light, 1=satellite, 1.5=satellite_trail, 2=packet, 3=spark
    pub dir_or_normal: [f32; 3],
    pub phase: f32,
    pub color: [f32; 4],
    pub size: f32,
    pub speed: f32,
    pub _pad0: f32,
    pub _pad1: f32,
}

#[derive(Clone, Copy, Debug, Pod, Zeroable)]
#[repr(C)]
pub struct GlobeUniforms {
    pub view_proj: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    pub camera_pos: [f32; 4],
    pub sun_dir: [f32; 4],
    pub params: [f32; 4], // [time, overlay, motion_blur, is_srgb]
    pub visual: [f32; 4], // [atmosphere_intensity, star_density, reduce_motion, reserved]
}

#[derive(Clone, Debug, Default)]
pub struct GlobeStaticGeometry {
    pub ocean_vertices: Vec<GlobeVertex>,
    pub ocean_indices: Vec<u32>,
    pub land_vertices: Vec<GlobeVertex>,
    pub border_vertices: Vec<GlobeVertex>,
    pub cloud_vertices: Vec<GlobeVertex>,
    pub cloud_indices: Vec<u32>,
    pub atmos_vertices: Vec<GlobeVertex>,
    pub atmos_indices: Vec<u32>,
    pub city_instances: Vec<InstanceData>,
    pub satellite_instances: Vec<InstanceData>,
}

#[derive(Clone, Debug, Default)]
pub struct GlobeDynamicGeometry {
    pub meshes: Vec<GlobeVertex>,
    pub lines: Vec<GlobeVertex>,
    pub instances: Vec<InstanceData>,
}

pub fn geo_to_vec3(lon_deg: f32, lat_deg: f32, radius: f32) -> [f32; 3] {
    let lon = lon_deg.to_radians();
    let lat = lat_deg.to_radians();
    let cos_lat = lat.cos();
    [
        radius * cos_lat * lon.cos(),
        radius * lat.sin(),
        radius * cos_lat * lon.sin(),
    ]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    [v[0] / len, v[1] / len, v[2] / len]
}

fn dot3(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale3(v: [f32; 3], s: f32) -> [f32; 3] {
    [v[0] * s, v[1] * s, v[2] * s]
}

fn slerp_unit(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let d = dot3(a, b).clamp(-0.9999, 0.9999);
    let omega = d.acos();
    if omega < 1e-4 {
        return normalize3(add3(scale3(a, 1.0 - t), scale3(b, t)));
    }
    let sin_omega = omega.sin();
    let w0 = ((1.0 - t) * omega).sin() / sin_omega;
    let w1 = (t * omega).sin() / sin_omega;
    normalize3(add3(scale3(a, w0), scale3(b, w1)))
}

fn cable_traffic_color(traffic: f32) -> [f32; 4] {
    let load = if traffic.is_finite() {
        (traffic / 4.0).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let idle = [0.04, 0.22, 1.0];
    let busy = [0.04, 1.25, 1.8];
    let peak = [1.25, 0.18, 1.7];
    let (from, to, blend) = if load < 0.55 {
        (idle, busy, load / 0.55)
    } else {
        (busy, peak, (load - 0.55) / 0.45)
    };
    [
        from[0] + (to[0] - from[0]) * blend,
        from[1] + (to[1] - from[1]) * blend,
        from[2] + (to[2] - from[2]) * blend,
        1.0,
    ]
}

fn mat4_mul(a: [[f32; 4]; 4], b: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let mut out = [[0.0; 4]; 4];
    for c in 0..4 {
        for r in 0..4 {
            out[c][r] =
                a[0][r] * b[c][0] + a[1][r] * b[c][1] + a[2][r] * b[c][2] + a[3][r] * b[c][3];
        }
    }
    out
}

fn mat4_mul_vec4(m: [[f32; 4]; 4], v: [f32; 4]) -> [f32; 4] {
    [
        m[0][0] * v[0] + m[1][0] * v[1] + m[2][0] * v[2] + m[3][0] * v[3],
        m[0][1] * v[0] + m[1][1] * v[1] + m[2][1] * v[2] + m[3][1] * v[3],
        m[0][2] * v[0] + m[1][2] * v[1] + m[2][2] * v[2] + m[3][2] * v[3],
        m[0][3] * v[0] + m[1][3] * v[1] + m[2][3] * v[2] + m[3][3] * v[3],
    ]
}

fn mat4_perspective(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
    let f = 1.0 / (fov_y_rad * 0.5).tan();
    let nf = 1.0 / (near - far);
    [
        [f / aspect.max(0.1), 0.0, 0.0, 0.0],
        [0.0, f, 0.0, 0.0],
        [0.0, 0.0, far * nf, -1.0],
        [0.0, 0.0, (far * near) * nf, 0.0],
    ]
}

fn mat4_look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> [[f32; 4]; 4] {
    let f = normalize3(sub3(target, eye));
    let s = normalize3(cross3(f, up));
    let u = cross3(s, f);
    [
        [s[0], u[0], -f[0], 0.0],
        [s[1], u[1], -f[1], 0.0],
        [s[2], u[2], -f[2], 0.0],
        [-dot3(s, eye), -dot3(u, eye), dot3(f, eye), 1.0],
    ]
}

fn mat4_inverse(m: [[f32; 4]; 4]) -> [[f32; 4]; 4] {
    let a = [
        m[0][0], m[0][1], m[0][2], m[0][3], m[1][0], m[1][1], m[1][2], m[1][3], m[2][0], m[2][1],
        m[2][2], m[2][3], m[3][0], m[3][1], m[3][2], m[3][3],
    ];
    let mut inv = [0.0_f32; 16];
    inv[0] = a[5] * a[10] * a[15] - a[5] * a[11] * a[14] - a[9] * a[6] * a[15]
        + a[9] * a[7] * a[14]
        + a[13] * a[6] * a[11]
        - a[13] * a[7] * a[10];
    inv[4] = -a[4] * a[10] * a[15] + a[4] * a[11] * a[14] + a[8] * a[6] * a[15]
        - a[8] * a[7] * a[14]
        - a[12] * a[6] * a[11]
        + a[12] * a[7] * a[10];
    inv[8] = a[4] * a[9] * a[15] - a[4] * a[11] * a[13] - a[8] * a[5] * a[15]
        + a[8] * a[7] * a[13]
        + a[12] * a[5] * a[11]
        - a[12] * a[7] * a[9];
    inv[12] = -a[4] * a[9] * a[14] + a[4] * a[10] * a[13] + a[8] * a[5] * a[14]
        - a[8] * a[6] * a[13]
        - a[12] * a[5] * a[10]
        + a[12] * a[6] * a[9];
    inv[1] = -a[1] * a[10] * a[15] + a[1] * a[11] * a[14] + a[9] * a[2] * a[15]
        - a[9] * a[3] * a[14]
        - a[13] * a[2] * a[11]
        + a[13] * a[3] * a[10];
    inv[5] = a[0] * a[10] * a[15] - a[0] * a[11] * a[14] - a[8] * a[2] * a[15]
        + a[8] * a[3] * a[14]
        + a[12] * a[2] * a[11]
        - a[12] * a[3] * a[10];
    inv[9] = -a[0] * a[9] * a[15] + a[0] * a[11] * a[13] + a[8] * a[1] * a[15]
        - a[8] * a[3] * a[13]
        - a[12] * a[1] * a[11]
        + a[12] * a[3] * a[9];
    inv[13] = a[0] * a[9] * a[14] - a[0] * a[10] * a[13] - a[8] * a[1] * a[14]
        + a[8] * a[2] * a[13]
        + a[12] * a[1] * a[10]
        - a[12] * a[2] * a[9];
    inv[2] = a[1] * a[6] * a[15] - a[1] * a[7] * a[14] - a[5] * a[2] * a[15]
        + a[5] * a[3] * a[14]
        + a[13] * a[2] * a[7]
        - a[13] * a[3] * a[6];
    inv[6] = -a[0] * a[6] * a[15] + a[0] * a[7] * a[14] + a[4] * a[2] * a[15]
        - a[4] * a[3] * a[14]
        - a[12] * a[2] * a[7]
        + a[12] * a[3] * a[6];
    inv[10] = a[0] * a[5] * a[15] - a[0] * a[7] * a[13] - a[4] * a[1] * a[15]
        + a[4] * a[3] * a[13]
        + a[12] * a[1] * a[7]
        - a[12] * a[3] * a[5];
    inv[14] = -a[0] * a[5] * a[14] + a[0] * a[6] * a[13] + a[4] * a[1] * a[14]
        - a[4] * a[2] * a[13]
        - a[12] * a[1] * a[6]
        + a[12] * a[2] * a[5];
    inv[3] = -a[1] * a[6] * a[11] + a[1] * a[7] * a[10] + a[5] * a[2] * a[11]
        - a[5] * a[3] * a[10]
        - a[9] * a[2] * a[7]
        + a[9] * a[3] * a[6];
    inv[7] = a[0] * a[6] * a[11] - a[0] * a[7] * a[10] - a[4] * a[2] * a[11]
        + a[4] * a[3] * a[10]
        + a[8] * a[2] * a[7]
        - a[8] * a[3] * a[6];
    inv[11] = -a[0] * a[5] * a[11] + a[0] * a[7] * a[9] + a[4] * a[1] * a[11]
        - a[4] * a[3] * a[9]
        - a[8] * a[1] * a[7]
        + a[8] * a[3] * a[5];
    inv[15] = a[0] * a[5] * a[10] - a[0] * a[6] * a[9] - a[4] * a[1] * a[10]
        + a[4] * a[2] * a[9]
        + a[8] * a[1] * a[6]
        - a[8] * a[2] * a[5];
    let det = a[0] * inv[0] + a[1] * inv[4] + a[2] * inv[8] + a[3] * inv[12];
    if det.abs() < 1e-8 {
        return [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
    }
    let idet = 1.0 / det;
    for v in &mut inv {
        *v *= idet;
    }
    [
        [inv[0], inv[1], inv[2], inv[3]],
        [inv[4], inv[5], inv[6], inv[7]],
        [inv[8], inv[9], inv[10], inv[11]],
        [inv[12], inv[13], inv[14], inv[15]],
    ]
}

#[derive(Clone, Debug)]
pub struct GlobeCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub tilt_yaw: f32,
    pub tilt_pitch: f32,
    vel_yaw: f32,
    vel_pitch: f32,
    target_yaw: f32,
    target_pitch: f32,
    target_distance: f32,
    easing: bool,
    whip_blur: f32,
    pub auto_rotate: bool,
    reduce_motion: bool,
    cursor: PhysicalPosition<f64>,
    left_dragging: bool,
    right_dragging: bool,
    right_dragged: bool,
    dragged: bool,
    drag_origin: PhysicalPosition<f64>,
    right_drag_origin: PhysicalPosition<f64>,
    last_cursor: PhysicalPosition<f64>,
    last_click_location: Option<(f64, f64)>,
    last_right_click_location: Option<(f64, f64)>,
}

impl Default for GlobeCamera {
    fn default() -> Self {
        let spec = RegionId::TokyoHq.spec();
        let yaw = spec.longitude.to_radians();
        let pitch = spec.latitude.to_radians();
        Self {
            yaw,
            pitch,
            distance: DEFAULT_CAMERA_DISTANCE,
            tilt_yaw: 0.0,
            tilt_pitch: 0.0,
            vel_yaw: 0.0,
            vel_pitch: 0.0,
            target_yaw: yaw,
            target_pitch: pitch,
            target_distance: DEFAULT_CAMERA_DISTANCE,
            easing: false,
            whip_blur: 0.0,
            auto_rotate: true,
            reduce_motion: false,
            cursor: PhysicalPosition::new(0.0, 0.0),
            left_dragging: false,
            right_dragging: false,
            right_dragged: false,
            dragged: false,
            drag_origin: PhysicalPosition::new(0.0, 0.0),
            right_drag_origin: PhysicalPosition::new(0.0, 0.0),
            last_cursor: PhysicalPosition::new(0.0, 0.0),
            last_click_location: None,
            last_right_click_location: None,
        }
    }
}

impl GlobeCamera {
    pub fn set_reduce_motion(&mut self, enabled: bool) {
        self.reduce_motion = enabled;
        if enabled {
            self.auto_rotate = false;
            self.vel_yaw = 0.0;
            self.vel_pitch = 0.0;
            self.whip_blur = 0.0;
        }
    }

    pub fn motion_blur_strength(&self) -> f32 {
        if self.easing {
            self.whip_blur.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn eye_position(&self) -> [f32; 3] {
        let cp = self.pitch.cos();
        [
            self.distance * cp * self.yaw.cos(),
            self.distance * self.pitch.sin(),
            self.distance * cp * self.yaw.sin(),
        ]
    }

    pub fn view_proj_matrices(&self, size: [u32; 2]) -> ([[f32; 4]; 4], [[f32; 4]; 4], [f32; 3]) {
        let eye = self.eye_position();
        let target = [self.tilt_yaw * 0.35, self.tilt_pitch * 0.35, 0.0];
        let view = mat4_look_at(eye, target, [0.0, 1.0, 0.0]);
        let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
        let proj = mat4_perspective(42.0_f32.to_radians(), aspect, 0.05, 50.0);
        let vp = mat4_mul(proj, view);
        let inv_vp = mat4_inverse(vp);
        (vp, inv_vp, eye)
    }

    pub fn handle_event(
        &mut self,
        event: &WindowEvent,
        size: [u32; 2],
        allow_interaction: bool,
    ) -> Option<RegionId> {
        match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = *position;
                let dx = (position.x - self.last_cursor.x) as f32;
                let dy = (position.y - self.last_cursor.y) as f32;
                if self.left_dragging {
                    let sens = 0.0042 * (self.distance - 0.85).max(0.25);
                    self.yaw += dx * sens;
                    self.pitch = (self.pitch + dy * sens).clamp(-1.42, 1.42);
                    self.vel_yaw = dx * sens * 24.0;
                    self.vel_pitch = dy * sens * 24.0;
                    self.easing = false;
                    self.whip_blur = 0.0;
                    let dist =
                        (position.x - self.drag_origin.x).hypot(position.y - self.drag_origin.y);
                    self.dragged |= dist > 4.0;
                } else if self.right_dragging {
                    self.tilt_yaw = (self.tilt_yaw - dx * 0.0015).clamp(-0.38, 0.38);
                    self.tilt_pitch = (self.tilt_pitch + dy * 0.0015).clamp(-0.38, 0.38);
                    let dist = (position.x - self.right_drag_origin.x)
                        .hypot(position.y - self.right_drag_origin.y);
                    self.right_dragged |= dist > 4.0;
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
                    self.last_click_location = None;
                    if allow_interaction {
                        self.left_dragging = true;
                        self.dragged = false;
                        self.drag_origin = self.cursor;
                        self.last_cursor = self.cursor;
                        self.vel_yaw = 0.0;
                        self.vel_pitch = 0.0;
                    }
                    None
                }
                ElementState::Released => {
                    if !self.left_dragging {
                        return None;
                    }
                    let was_dragged = self.dragged;
                    self.left_dragging = false;
                    self.dragged = false;
                    if allow_interaction && !was_dragged {
                        self.last_click_location = self.geo_at(self.cursor, size);
                        self.node_at(self.cursor, size)
                    } else {
                        self.last_click_location = None;
                        None
                    }
                }
            },
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Right,
                ..
            } => match state {
                ElementState::Pressed => {
                    self.right_dragging = allow_interaction;
                    self.right_dragged = false;
                    self.right_drag_origin = self.cursor;
                    self.last_right_click_location = None;
                    self.last_cursor = self.cursor;
                    None
                }
                ElementState::Released => {
                    self.finish_right_pointer(size, allow_interaction);
                    None
                }
            },
            WindowEvent::MouseWheel { delta, .. } if allow_interaction => {
                let amount = match delta {
                    MouseScrollDelta::LineDelta(_, y) => *y * 0.24,
                    MouseScrollDelta::PixelDelta(pos) => pos.y as f32 * 0.0025,
                };
                self.target_distance =
                    (self.target_distance - amount).clamp(MIN_CAMERA_DISTANCE, MAX_CAMERA_DISTANCE);
                self.easing = true;
                None
            }
            _ => None,
        }
    }

    fn finish_right_pointer(&mut self, size: [u32; 2], allow_interaction: bool) {
        let pressed_on_map = self.right_dragging;
        let was_dragged = self.right_dragged;
        self.right_dragging = false;
        self.right_dragged = false;
        self.last_cursor = self.cursor;
        self.last_right_click_location = if allow_interaction && pressed_on_map && !was_dragged {
            self.geo_at(self.cursor, size)
        } else {
            None
        };
    }

    pub fn focus_region(&mut self, id: RegionId) {
        let spec = id.spec();
        self.target_yaw = spec.longitude.to_radians();
        self.target_pitch = spec.latitude.to_radians().clamp(-1.35, 1.35);
        self.target_distance = 1.95;
        self.tilt_yaw = 0.0;
        self.tilt_pitch = 0.0;
        self.vel_yaw = 0.0;
        self.vel_pitch = 0.0;
        self.easing = true;
        self.whip_blur = 0.85;
    }

    pub fn reset(&mut self) {
        self.focus_region(RegionId::TokyoHq);
        self.target_distance = DEFAULT_CAMERA_DISTANCE;
    }

    pub fn advance(&mut self, delta_seconds: f32) {
        let dt = delta_seconds.min(0.05);
        if self.reduce_motion {
            if self.easing {
                self.yaw = self.target_yaw;
                self.pitch = self.target_pitch;
                self.distance = self.target_distance;
                self.easing = false;
            }
            self.vel_yaw = 0.0;
            self.vel_pitch = 0.0;
            self.whip_blur = 0.0;
            return;
        }
        if self.auto_rotate && !self.left_dragging && !self.easing {
            self.yaw += dt * 0.11;
        }
        if self.easing {
            let t = 1.0 - (-7.5 * dt).exp();
            let dyaw = shortest_angle(self.yaw, self.target_yaw);
            self.yaw += dyaw * t;
            self.pitch += (self.target_pitch - self.pitch) * t;
            self.distance += (self.target_distance - self.distance) * t;
            let angular_speed = (dyaw.abs() + (self.target_pitch - self.pitch).abs()).min(1.0);
            self.whip_blur = (angular_speed * 1.4).clamp(0.0, 1.0);
            if dyaw.abs() < 0.001
                && (self.target_pitch - self.pitch).abs() < 0.001
                && (self.target_distance - self.distance).abs() < 0.002
            {
                self.yaw = self.target_yaw;
                self.pitch = self.target_pitch;
                self.distance = self.target_distance;
                self.easing = false;
                self.whip_blur = 0.0;
            }
        } else if !self.left_dragging {
            self.yaw += self.vel_yaw * dt;
            self.pitch = (self.pitch + self.vel_pitch * dt).clamp(-1.42, 1.42);
            let damping = (-5.5 * dt).exp();
            self.vel_yaw *= damping;
            self.vel_pitch *= damping;
            self.target_distance = self.distance;
            self.whip_blur = 0.0;
        }
    }

    pub fn screen_ray(
        &self,
        cursor: PhysicalPosition<f64>,
        size: [u32; 2],
    ) -> ([f32; 3], [f32; 3]) {
        let eye = self.eye_position();
        let target = [self.tilt_yaw * 0.35, self.tilt_pitch * 0.35, 0.0];
        let forward = normalize3(sub3(target, eye));
        let right = normalize3(cross3(forward, [0.0, 1.0, 0.0]));
        let up = cross3(right, forward);
        let ndc_x = (2.0 * cursor.x as f32 / size[0].max(1) as f32) - 1.0;
        let ndc_y = 1.0 - (2.0 * cursor.y as f32 / size[1].max(1) as f32);
        let aspect = size[0].max(1) as f32 / size[1].max(1) as f32;
        let tan_half_fov = (42.0_f32.to_radians() * 0.5).tan();
        let horizontal = ndc_x * aspect * tan_half_fov;
        let vertical = ndc_y * tan_half_fov;
        let direction = add3(
            forward,
            add3(scale3(right, horizontal), scale3(up, vertical)),
        );
        (eye, normalize3(direction))
    }

    pub fn pick_sphere(&self, cursor: PhysicalPosition<f64>, size: [u32; 2]) -> Option<[f32; 3]> {
        let (ro, rd) = self.screen_ray(cursor, size);
        let r = 1.0_f32;
        let b = dot3(ro, rd);
        let c = dot3(ro, ro) - r * r;
        let disc = b * b - c;
        if disc < 0.0 {
            return None;
        }
        let t = -b - disc.sqrt();
        if t <= 0.0 {
            return None;
        }
        Some(normalize3(add3(ro, scale3(rd, t))))
    }

    pub fn geo_at(&self, cursor: PhysicalPosition<f64>, size: [u32; 2]) -> Option<(f64, f64)> {
        let hit = self.pick_sphere(cursor, size)?;
        let latitude = f64::from(hit[1].clamp(-1.0, 1.0).asin().to_degrees());
        let longitude = f64::from(hit[2].atan2(hit[0]).to_degrees());
        Some((latitude, longitude))
    }

    pub fn cursor_location(&self, size: [u32; 2]) -> Option<(f64, f64)> {
        self.geo_at(self.cursor, size)
    }

    pub fn take_click_location(&mut self) -> Option<(f64, f64)> {
        self.last_click_location.take()
    }

    pub fn cursor_position(&self) -> (f64, f64) {
        (self.cursor.x, self.cursor.y)
    }

    pub fn take_right_click_location(&mut self) -> Option<(f64, f64)> {
        self.last_right_click_location.take()
    }

    pub fn node_at(&self, cursor: PhysicalPosition<f64>, size: [u32; 2]) -> Option<RegionId> {
        let hit = self.pick_sphere(cursor, size)?;
        let threshold_cos = (0.095_f32 * (self.distance / 2.2).clamp(0.5, 1.3)).cos();
        let mut best: Option<(RegionId, f32)> = None;
        for id in RegionId::ALL {
            for (lon, lat, _) in markers_for_region(id) {
                let n = geo_to_vec3(lon, lat, 1.0);
                let d = dot3(hit, n);
                if d >= threshold_cos && best.map_or(true, |(_, bd)| d > bd) {
                    best = Some((id, d));
                }
            }
        }
        best.map(|(id, _)| id)
    }

    pub fn hovered_node(&self, size: [u32; 2]) -> Option<RegionId> {
        self.node_at(self.cursor, size)
    }

    pub fn project_to_screen(&self, world_pos: [f32; 3], size: [u32; 2]) -> Option<[f32; 2]> {
        let (vp, _, eye) = self.view_proj_matrices(size);
        let normal = normalize3(world_pos);
        let to_cam = normalize3(sub3(eye, world_pos));
        if dot3(normal, to_cam) < 0.15 {
            return None;
        }
        let clip = mat4_mul_vec4(vp, [world_pos[0], world_pos[1], world_pos[2], 1.0]);
        if clip[3] <= 0.001 {
            return None;
        }
        let ndc_x = clip[0] / clip[3];
        let ndc_y = clip[1] / clip[3];
        if ndc_x.abs() > 1.05 || ndc_y.abs() > 1.05 {
            return None;
        }
        Some([
            (ndc_x * 0.5 + 0.5) * size[0] as f32,
            (0.5 - ndc_y * 0.5) * size[1] as f32,
        ])
    }

    pub fn node_labels(&self, simulation: &Simulation, size: [u32; 2]) -> Vec<MapNodeLabel> {
        let mut labels = Vec::new();
        for node in &simulation.nodes {
            let health = if !node.owned {
                NodeHealth::Locked
            } else if !node.operational || node.temperature_c >= 90.0 {
                NodeHealth::Overheating
            } else if node.temperature_c >= 80.0 {
                NodeHealth::Throttling
            } else {
                NodeHealth::Healthy
            };
            let rival_owner = simulation
                .rivals
                .iter()
                .find(|r| r.active && r.hubs.iter().any(|h| h.region == node.id));
            for (lon, lat, site) in markers_for_region(node.id) {
                let pos = geo_to_vec3(lon, lat, 1.012);
                let Some(screen_position) = self.project_to_screen(pos, size) else {
                    continue;
                };
                labels.push(MapNodeLabel {
                    id: node.id,
                    screen_position,
                    site,
                    owned: node.owned,
                    level: node.level,
                    health,
                    rival: rival_owner.map(|r| r.name.clone()),
                    color: rival_owner.map_or([124, 58, 237], |r| r.color),
                });
            }
        }
        labels
    }
}

fn shortest_angle(from: f32, to: f32) -> f32 {
    let mut diff = (to - from) % std::f32::consts::TAU;
    if diff > std::f32::consts::PI {
        diff -= std::f32::consts::TAU;
    } else if diff < -std::f32::consts::PI {
        diff += std::f32::consts::TAU;
    }
    diff
}

fn markers_for_region(id: RegionId) -> Vec<(f32, f32, &'static str)> {
    if id == RegionId::NorthAmerica {
        return vec![(-122.33, 47.61, "West"), (-74.0, 40.71, "East")];
    }
    let spec = id.spec();
    vec![(spec.longitude, spec.latitude, "")]
}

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

pub fn build_static_globe_geometry() -> GlobeStaticGeometry {
    static STATIC: OnceLock<GlobeStaticGeometry> = OnceLock::new();
    STATIC
        .get_or_init(build_static_globe_geometry_uncached)
        .clone()
}

fn build_static_globe_geometry_uncached() -> GlobeStaticGeometry {
    let mut out = GlobeStaticGeometry::default();
    build_uv_sphere(
        &mut out.ocean_vertices,
        &mut out.ocean_indices,
        1.0,
        96,
        48,
        [0.002, 0.005, 0.015, 1.0], // #03060E linear
    );
    build_uv_sphere(
        &mut out.cloud_vertices,
        &mut out.cloud_indices,
        1.015,
        72,
        36,
        [0.85, 0.92, 1.0, 0.25],
    );
    build_uv_sphere(
        &mut out.atmos_vertices,
        &mut out.atmos_indices,
        1.07,
        64,
        32,
        [0.04, 0.45, 0.78, 0.35],
    );

    let grat_color = [0.04, 0.07, 0.12, 0.28];
    for lon_step in (-180..180).step_by(15) {
        let lon = lon_step as f32;
        for lat_step in (-84..84).step_by(4) {
            let p0 = geo_to_vec3(lon, lat_step as f32, 1.001);
            let p1 = geo_to_vec3(lon, (lat_step + 4) as f32, 1.001);
            out.border_vertices
                .push(vtx(p0, normalize3(p0), grat_color, 0.0, 0.0, 0.0));
            out.border_vertices
                .push(vtx(p1, normalize3(p1), grat_color, 0.0, 0.0, 0.0));
        }
    }
    for lat_step in (-75..=75).step_by(15) {
        let lat = lat_step as f32;
        for lon_step in (-180..180).step_by(4) {
            let p0 = geo_to_vec3(lon_step as f32, lat, 1.001);
            let p1 = geo_to_vec3((lon_step + 4) as f32, lat, 1.001);
            out.border_vertices
                .push(vtx(p0, normalize3(p0), grat_color, 0.0, 0.0, 0.0));
            out.border_vertices
                .push(vtx(p1, normalize3(p1), grat_color, 0.0, 0.0, 0.0));
        }
    }

    let collection: NaturalEarthCollection =
        serde_json::from_str(EMBEDDED_LAND).expect("valid embedded ne_50m_land.geojson");
    let mut land_sample_points: Vec<[f32; 3]> = Vec::new();
    for feature in collection.features {
        match feature.geometry {
            NaturalEarthGeometry::Polygon(rings) => {
                add_land_polygon(&rings, &mut out, &mut land_sample_points);
            }
            NaturalEarthGeometry::MultiPolygon(polys) => {
                for rings in polys {
                    add_land_polygon(&rings, &mut out, &mut land_sample_points);
                }
            }
        }
    }

    // Step 1: Instance 2,200+ micro city/demand light quads (#F59E0B) across real land coordinates
    let target_cities = 2_240;
    if !land_sample_points.is_empty() {
        let stride = (land_sample_points.len() / target_cities).max(1);
        for (i, pos) in land_sample_points
            .iter()
            .step_by(stride)
            .take(target_cities)
            .enumerate()
        {
            let n = normalize3(*pos);
            let phase = (i as f32 * 0.618_034) % 1.0;
            out.city_instances.push(InstanceData {
                world_pos: scale3(n, 1.004),
                kind: 0.0,
                dir_or_normal: n,
                phase,
                color: [1.15, 0.43, 0.018, 0.82],
                size: 0.0024 + (phase * 0.0015),
                speed: 0.0,
                _pad0: 0.0,
                _pad1: 0.0,
            });
        }
    }
    let metro_centers: [(f32, f32); 7] = [
        (-74.006, 40.7128),
        (-0.1278, 51.5074),
        (139.6917, 35.6895),
        (2.3522, 48.8566),
        (72.8777, 19.0760),
        (-46.6333, -23.5505),
        (3.3792, 6.5244),
    ];
    for (city_index, (longitude, latitude)) in metro_centers.into_iter().enumerate() {
        let lat_cos = latitude.to_radians().cos().abs().max(0.2);
        for point_index in 0..32 {
            let seed = (city_index * 32 + point_index) as f32;
            let angle = seed * 2.399_963_1;
            let radius = 0.35 + (point_index as f32 / 31.0).sqrt() * 2.2;
            let lon = longitude as f32 + angle.cos() * radius / lat_cos;
            let lat = latitude as f32 + angle.sin() * radius;
            let n = geo_to_vec3(lon, lat, 1.004);
            let phase = (seed * 0.618_034) % 1.0;
            out.city_instances.push(InstanceData {
                world_pos: n,
                kind: 0.0,
                dir_or_normal: normalize3(n),
                phase,
                color: [1.55, 0.66, 0.11, 0.94],
                size: 0.0032 + phase * 0.0011,
                speed: 0.0,
                _pad0: 0.0,
                _pad1: 0.0,
            });
        }
    }

    // Step 1: Instance 64 low-orbit satellites slowly circling Earth on tilted orbital planes
    for i in 0..64 {
        let fi = i as f32;
        let tilt_lon = (fi * 28.5) % 360.0;
        let incl = (25.0 + (fi * 17.0) % 62.0).to_radians();
        let axis = normalize3([
            incl.sin() * tilt_lon.to_radians().cos(),
            incl.cos(),
            incl.sin() * tilt_lon.to_radians().sin(),
        ]);
        let start = geo_to_vec3(
            (fi * 41.0) % 360.0 - 180.0,
            ((fi * 13.0) % 110.0) - 55.0,
            1.0,
        );
        let tangent = normalize3(cross3(axis, start));
        let orbit_pos = normalize3(cross3(tangent, axis));
        let satellite = InstanceData {
            world_pos: scale3(orbit_pos, 1.11 + (fi % 5.0) * 0.015),
            kind: 1.0,
            dir_or_normal: axis,
            phase: (fi * 0.37) % std::f32::consts::TAU,
            color: if i % 4 == 0 {
                [0.15, 1.6, 2.0, 1.0]
            } else {
                [1.4, 1.5, 1.7, 0.95]
            },
            size: 0.0075,
            speed: 0.08 + (fi % 4.0) * 0.025,
            _pad0: 0.0,
            _pad1: 0.0,
        };
        out.satellite_instances.push(satellite);
        for (trail_phase, intensity) in [(0.055, 0.22), (0.11, 0.09)] {
            let mut trail = satellite;
            trail.kind = 1.5;
            trail.phase -= trail_phase;
            trail.color = [
                satellite.color[0] * intensity,
                satellite.color[1] * intensity,
                satellite.color[2] * intensity,
                intensity,
            ];
            trail.size = satellite.size * 0.58;
            out.satellite_instances.push(trail);
        }
    }

    out
}

fn build_uv_sphere(
    verts: &mut Vec<GlobeVertex>,
    indices: &mut Vec<u32>,
    radius: f32,
    slices: u32,
    stacks: u32,
    color: [f32; 4],
) {
    for y in 0..=stacks {
        let v = y as f32 / stacks as f32;
        let lat = (0.5 - v) * std::f32::consts::PI;
        let cos_lat = lat.cos();
        let sin_lat = lat.sin();
        for x in 0..=slices {
            let u = x as f32 / slices as f32;
            let lon = u * std::f32::consts::TAU;
            let n = [cos_lat * lon.cos(), sin_lat, cos_lat * lon.sin()];
            let p = scale3(n, radius);
            verts.push(vtx(p, n, color, u, 0.0, 0.0));
        }
    }
    let stride = slices + 1;
    for y in 0..stacks {
        for x in 0..slices {
            let i0 = y * stride + x;
            let i1 = i0 + 1;
            let i2 = i0 + stride;
            let i3 = i2 + 1;
            indices.extend_from_slice(&[i0, i1, i2, i1, i3, i2]);
        }
    }
}

fn add_land_polygon(
    rings: &[Vec<[f64; 2]>],
    out: &mut GlobeStaticGeometry,
    samples: &mut Vec<[f32; 3]>,
) {
    let mut coords = Vec::new();
    let mut holes = Vec::new();
    let mut clean_rings = Vec::new();
    for (idx, ring) in rings.iter().enumerate() {
        let cleaned: Vec<[f64; 2]> = ring
            .iter()
            .copied()
            .filter(|p| p[0].is_finite() && p[1].is_finite())
            .collect();
        if cleaned.len() < 3 {
            continue;
        }
        if idx > 0 {
            holes.push(coords.len() / 2);
        }
        for [lon, lat] in &cleaned {
            coords.push(*lon);
            coords.push(*lat);
        }
        clean_rings.push(cleaned);
    }
    if clean_rings.is_empty() {
        return;
    }
    let Ok(tris) = earcutr::earcut(&coords, &holes, 2) else {
        return;
    };
    let land_color = [0.012, 0.022, 0.064, 1.0];
    for tri in tris.chunks_exact(3) {
        let a = [coords[tri[0] * 2] as f32, coords[tri[0] * 2 + 1] as f32];
        let b = [coords[tri[1] * 2] as f32, coords[tri[1] * 2 + 1] as f32];
        let c = [coords[tri[2] * 2] as f32, coords[tri[2] * 2 + 1] as f32];
        let centroid = geo_to_vec3(
            (a[0] + b[0] + c[0]) / 3.0,
            (a[1] + b[1] + c[1]) / 3.0,
            1.004,
        );
        if centroid[1].abs() < 0.88 {
            samples.push(centroid);
        }
        push_subdivided_land_tri(a, b, c, 0, land_color, &mut out.land_vertices);
    }

    let coast_color = [0.045, 0.075, 0.14, 0.96];
    for ring in clean_rings {
        for i in 0..ring.len() {
            let p0 = ring[i];
            let p1 = ring[(i + 1) % ring.len()];
            let dlon = (p1[0] - p0[0]).abs() as f32;
            let dlat = (p1[1] - p0[1]).abs() as f32;
            let steps = ((dlon.max(dlat) / 3.0).ceil() as usize).clamp(1, 16);
            for s in 0..steps {
                let t0 = s as f32 / steps as f32;
                let t1 = (s + 1) as f32 / steps as f32;
                let lon0 = p0[0] as f32 + (p1[0] as f32 - p0[0] as f32) * t0;
                let lat0 = p0[1] as f32 + (p1[1] as f32 - p0[1] as f32) * t0;
                let lon1 = p0[0] as f32 + (p1[0] as f32 - p0[0] as f32) * t1;
                let lat1 = p0[1] as f32 + (p1[1] as f32 - p0[1] as f32) * t1;
                let v0 = geo_to_vec3(lon0, lat0, 1.003);
                let v1 = geo_to_vec3(lon1, lat1, 1.003);
                out.border_vertices
                    .push(vtx(v0, normalize3(v0), coast_color, 0.0, 0.0, 1.0));
                out.border_vertices
                    .push(vtx(v1, normalize3(v1), coast_color, 0.0, 0.0, 1.0));
            }
        }
    }
}

fn push_subdivided_land_tri(
    a: [f32; 2],
    b: [f32; 2],
    c: [f32; 2],
    depth: u8,
    color: [f32; 4],
    out: &mut Vec<GlobeVertex>,
) {
    let max_edge = (a[0] - b[0])
        .abs()
        .max((b[0] - c[0]).abs())
        .max((c[0] - a[0]).abs())
        .max((a[1] - b[1]).abs())
        .max((b[1] - c[1]).abs())
        .max((c[1] - a[1]).abs());
    if depth < 3 && max_edge > 4.5 {
        let ab = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let bc = [(b[0] + c[0]) * 0.5, (b[1] + c[1]) * 0.5];
        let ca = [(c[0] + a[0]) * 0.5, (c[1] + a[1]) * 0.5];
        push_subdivided_land_tri(a, ab, ca, depth + 1, color, out);
        push_subdivided_land_tri(ab, b, bc, depth + 1, color, out);
        push_subdivided_land_tri(ca, bc, c, depth + 1, color, out);
        push_subdivided_land_tri(ab, bc, ca, depth + 1, color, out);
        return;
    }
    let pa = geo_to_vec3(a[0], a[1], 1.002);
    let pb = geo_to_vec3(b[0], b[1], 1.002);
    let pc = geo_to_vec3(c[0], c[1], 1.002);
    let na = normalize3(pa);
    let tri_n = cross3(sub3(pb, pa), sub3(pc, pa));
    if dot3(tri_n, na) >= 0.0 {
        out.push(vtx(pa, na, color, 0.0, 0.0, 2.0));
        out.push(vtx(pb, normalize3(pb), color, 0.0, 0.0, 2.0));
        out.push(vtx(pc, normalize3(pc), color, 0.0, 0.0, 2.0));
    } else {
        out.push(vtx(pa, na, color, 0.0, 0.0, 2.0));
        out.push(vtx(pc, normalize3(pc), color, 0.0, 0.0, 2.0));
        out.push(vtx(pb, normalize3(pb), color, 0.0, 0.0, 2.0));
    }
}

pub fn build_dynamic_globe_geometry(
    simulation: &Simulation,
    overlay: MapOverlay,
    elapsed: f32,
    traffic: f32,
) -> GlobeDynamicGeometry {
    let mut out = GlobeDynamicGeometry::default();
    let packet_color = cable_traffic_color(traffic);

    let cable_pairs = [
        (RegionId::TokyoHq, RegionId::EastAsia),
        (RegionId::TokyoHq, RegionId::NorthAmerica),
        (RegionId::EastAsia, RegionId::Europe),
        (RegionId::Europe, RegionId::Africa),
        (RegionId::Europe, RegionId::NorthAmerica),
        (RegionId::NorthAmerica, RegionId::SouthAmerica),
        (RegionId::Africa, RegionId::SouthAmerica),
        (RegionId::TokyoHq, RegionId::Oceania),
        (RegionId::EastAsia, RegionId::Oceania),
    ];
    for (pair_idx, (src, dst)) in cable_pairs.into_iter().enumerate() {
        let unlocked = simulation.node(src).owned && simulation.node(dst).owned;
        let is_private = simulation.subsea_cables.iter().any(|c| {
            (c.source == src && c.destination == dst) || (c.source == dst && c.destination == src)
        });
        let broken = simulation.subsea_cables.iter().any(|c| {
            ((c.source == src && c.destination == dst) || (c.source == dst && c.destination == src))
                && c.broken_seconds > 0.0
        });
        let color = if broken {
            [1.6, 0.12, 0.06, 0.9]
        } else if is_private {
            let mut color = packet_color;
            color[3] = 0.95;
            color
        } else if unlocked {
            let mut color = packet_color;
            color[3] = 0.85;
            color
        } else {
            [0.08, 0.11, 0.18, 0.32]
        };
        let s_spec = src.spec();
        let d_spec = dst.spec();
        add_slerp_arc(
            &mut out.lines,
            (s_spec.longitude, s_spec.latitude),
            (d_spec.longitude, d_spec.latitude),
            color,
            if unlocked { 1.0 } else { 0.0 },
            if unlocked { 3.0 } else { 0.0 },
        );

        // Step 1: Instanced glowing data packet pulses traveling along unlocked 3D great-circle cables
        if unlocked && !broken {
            let a = geo_to_vec3(s_spec.longitude, s_spec.latitude, 1.0);
            let b = geo_to_vec3(d_spec.longitude, d_spec.latitude, 1.0);
            let arc_angle = dot3(a, b).clamp(-1.0, 1.0).acos();
            for p_idx in 0..3 {
                let packet_rate = 0.28 * (1.0 + traffic.clamp(0.0, 4.0) * 0.3);
                let t = ((elapsed * packet_rate + p_idx as f32 * 0.333 + pair_idx as f32 * 0.11)
                    % 1.0)
                    .clamp(0.0, 1.0);
                let r = 1.005 + 0.08 * (std::f32::consts::PI * t).sin() * arc_angle;
                let n = slerp_unit(a, b, t);
                out.instances.push(InstanceData {
                    world_pos: scale3(n, r),
                    kind: 2.0,
                    dir_or_normal: n,
                    phase: t,
                    color: packet_color,
                    size: 0.011,
                    speed: 0.0,
                    _pad0: 0.0,
                    _pad1: 0.0,
                });
            }
        }
    }
    for (cable_idx, cable) in simulation.subsea_cables.iter().enumerate() {
        let is_default_route = cable_pairs.iter().any(|(src, dst)| {
            (cable.source == *src && cable.destination == *dst)
                || (cable.source == *dst && cable.destination == *src)
        });
        if is_default_route {
            continue;
        }
        let broken = cable.broken_seconds > 0.0;
        let source = cable.source.spec();
        let destination = cable.destination.spec();
        add_slerp_arc(
            &mut out.lines,
            (source.longitude, source.latitude),
            (destination.longitude, destination.latitude),
            if broken {
                [1.6, 0.12, 0.06, 0.9]
            } else {
                let mut color = packet_color;
                color[3] = 0.95;
                color
            },
            if broken { 0.0 } else { 1.0 },
            if broken { 0.0 } else { 3.0 },
        );
        if !broken {
            let a = geo_to_vec3(source.longitude, source.latitude, 1.0);
            let b = geo_to_vec3(destination.longitude, destination.latitude, 1.0);
            let arc_angle = dot3(a, b).clamp(-1.0, 1.0).acos();
            for packet_index in 0..3 {
                let phase_offset = packet_index as f32 * 0.333 + cable_idx as f32 * 0.11;
                let t = ((elapsed * 0.28 * (1.0 + traffic.clamp(0.0, 4.0) * 0.3) + phase_offset)
                    % 1.0)
                    .clamp(0.0, 1.0);
                let radius = 1.005 + 0.08 * (std::f32::consts::PI * t).sin() * arc_angle;
                let normal = slerp_unit(a, b, t);
                out.instances.push(InstanceData {
                    world_pos: scale3(normal, radius),
                    kind: 2.0,
                    dir_or_normal: normal,
                    phase: t,
                    color: packet_color,
                    size: 0.011,
                    speed: 0.0,
                    _pad0: 0.0,
                    _pad1: 0.0,
                });
            }
        }
    }

    // Step 2 & 6: Hard-surface 3D Hexagonal Pylons, Ring Collars, Tokyo HQ Spire & Spark Particles
    for node in &simulation.nodes {
        let stats = simulation.node_stats(node.id);
        let ring_color = if !node.owned {
            [0.14, 0.18, 0.28, 0.55]
        } else if !node.operational || node.temperature_c >= 90.0 {
            [1.9, 0.12, 0.12, 1.0] // HDR #EF4444
        } else if node.temperature_c >= 80.0 {
            [1.7, 0.65, 0.04, 1.0] // HDR #F59E0B
        } else {
            [0.45, 0.12, 1.75, 1.0] // HDR #7C3AED
        };

        let is_tokyo = node.id == RegionId::TokyoHq;
        let radius_deg = match overlay {
            MapOverlay::ThermalPower if node.owned => 0.032 + (stats.temperature_c / 140.0) * 0.02,
            _ => 0.024 + f32::from(node.level) * 0.0025,
        };

        for (lon, lat, _) in markers_for_region(node.id) {
            // Hard-surface hexagonal pylon mesh on sphere normal
            let height = if !node.owned {
                0.012
            } else if is_tokyo {
                0.042 + f32::from(node.level) * 0.005
            } else {
                0.022 + f32::from(node.level) * 0.004
            };
            let base_r = if is_tokyo { 0.013 } else { 0.0095 };
            add_hex_pylon_mesh(&mut out.meshes, lon, lat, 1.001, height, base_r, ring_color);

            // Tiered concentric ring collars matching hub level (Lv. 1–5+)
            let collar_count = if node.owned {
                usize::from(node.level.clamp(1, 5))
            } else {
                1
            };
            for tier in 0..collar_count {
                let collar_r = 1.005 + tier as f32 * 0.0045;
                let collar_rad = radius_deg * (1.0 - tier as f32 * 0.12);
                add_tangent_ring(
                    &mut out.lines,
                    lon,
                    lat,
                    collar_r,
                    collar_rad,
                    ring_color,
                    24,
                    4.0,
                );
            }

            // Tokyo HQ dual rotating orbital halo rings
            if is_tokyo && node.owned {
                add_orbital_ring(
                    &mut out.lines,
                    lon,
                    lat,
                    1.045,
                    0.036,
                    [0.12, 1.65, 2.1, 0.95],
                    32,
                    elapsed * 1.4,
                    0.48,
                );
                add_orbital_ring(
                    &mut out.lines,
                    lon,
                    lat,
                    1.052,
                    0.026,
                    [0.7, 0.25, 2.0, 0.9],
                    28,
                    -elapsed * 1.1,
                    -0.48,
                );
            }

            // Step 4: Localized animated storm/heatwave cells over hubs when weather events trigger
            if node.owned && node.weather_remaining_seconds > 0.0 {
                let spin = elapsed * 2.2;
                add_tangent_ring(
                    &mut out.lines,
                    lon + spin.cos() * 0.3,
                    lat + spin.sin() * 0.3,
                    1.016,
                    0.052 + (elapsed * 3.0).sin() * 0.005,
                    [1.6, 0.42, 0.06, 0.85],
                    28,
                    5.0,
                );
            }

            // Step 6: Hub spark/surge particles rising from busy or overheated hubs
            if node.owned && node.racks > 0 {
                let overheated = node.temperature_c >= 85.0;
                let spark_color = if overheated {
                    [2.0, 0.18, 0.08, 0.95]
                } else {
                    [0.15, 1.5, 2.0, 0.85]
                };
                let n = geo_to_vec3(lon, lat, 1.0);
                for s_idx in 0..4 {
                    let lift = (elapsed * 0.65 + s_idx as f32 * 0.25) % 1.0;
                    let r = 1.012 + lift * 0.045;
                    out.instances.push(InstanceData {
                        world_pos: scale3(n, r),
                        kind: 3.0,
                        dir_or_normal: n,
                        phase: lift,
                        color: [
                            spark_color[0],
                            spark_color[1],
                            spark_color[2],
                            spark_color[3] * (1.0 - lift),
                        ],
                        size: if overheated { 0.0085 } else { 0.006 },
                        speed: 0.0,
                        _pad0: 0.0,
                        _pad1: 0.0,
                    });
                }
            }
        }
    }

    // 6 AI Rival Hubs visible as hard-surface pylons on the 3D globe
    for rival in simulation.rivals.iter().filter(|r| r.active) {
        let rc = [
            (rival.color[0] as f32 / 255.0).powf(2.2) * 1.4,
            (rival.color[1] as f32 / 255.0).powf(2.2) * 1.4,
            (rival.color[2] as f32 / 255.0).powf(2.2) * 1.4,
            0.9,
        ];
        for hub in &rival.hubs {
            let (latitude, longitude) = hub.coordinates();
            let longitude = longitude as f32;
            let latitude = latitude as f32;
            add_hex_pylon_mesh(
                &mut out.meshes,
                longitude,
                latitude,
                1.001,
                0.018 + f32::from(hub.level.min(5)) * 0.002,
                0.007,
                rc,
            );
            add_tangent_ring(
                &mut out.lines,
                longitude,
                latitude,
                1.006,
                0.025 + f32::from(hub.level.min(5)) * 0.002,
                rc,
                20,
                4.0,
            );
        }
    }

    let mut player_locations = simulation
        .nodes
        .iter()
        .filter(|node| node.owned)
        .map(|node| {
            let spec = node.id.spec();
            (f64::from(spec.latitude), f64::from(spec.longitude))
        })
        .collect::<Vec<_>>();
    player_locations.extend(
        simulation
            .player_data_centers
            .iter()
            .map(|center| (center.latitude, center.longitude)),
    );
    let owned_region_count = simulation.nodes.iter().filter(|node| node.owned).count();
    for (center_index, center) in simulation.player_data_centers.iter().enumerate() {
        let latitude = center.latitude as f32;
        let longitude = center.longitude as f32;
        let ring_color = [0.12, 1.65, 2.1, 1.0];
        let level = center.level.clamp(1, 5);
        add_hex_pylon_mesh(
            &mut out.meshes,
            longitude,
            latitude,
            1.001,
            0.022 + f32::from(level) * 0.004,
            0.0095,
            ring_color,
        );
        for tier in 0..usize::from(level) {
            add_tangent_ring(
                &mut out.lines,
                longitude,
                latitude,
                1.005 + tier as f32 * 0.0045,
                0.028 * (1.0 - tier as f32 * 0.1),
                ring_color,
                24,
                4.0,
            );
        }

        let source_index = owned_region_count + center_index;
        if let Some((source_latitude, source_longitude)) = player_locations
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != source_index)
            .min_by(|(_, left), (_, right)| {
                let center_normal = geo_to_vec3(longitude, latitude, 1.0);
                let left_normal = geo_to_vec3(left.1 as f32, left.0 as f32, 1.0);
                let right_normal = geo_to_vec3(right.1 as f32, right.0 as f32, 1.0);
                dot3(center_normal, right_normal).total_cmp(&dot3(center_normal, left_normal))
            })
            .map(|(_, (lat, lon))| (*lat as f32, *lon as f32))
        {
            add_slerp_arc(
                &mut out.lines,
                (source_longitude, source_latitude),
                (longitude, latitude),
                [0.08, 1.15, 1.8, 0.9],
                1.0,
                3.0,
            );
            let a = geo_to_vec3(source_longitude, source_latitude, 1.0);
            let b = geo_to_vec3(longitude, latitude, 1.0);
            let arc_angle = dot3(a, b).clamp(-1.0, 1.0).acos();
            for packet_index in 0..2 {
                let phase = (elapsed * (0.24 + traffic.clamp(0.0, 4.0) * 0.08)
                    + packet_index as f32 * 0.5)
                    .rem_euclid(1.0);
                let normal = slerp_unit(a, b, phase);
                let radius = 1.005 + 0.08 * (std::f32::consts::PI * phase).sin() * arc_angle;
                out.instances.push(InstanceData {
                    world_pos: scale3(normal, radius),
                    kind: 2.0,
                    dir_or_normal: normal,
                    phase,
                    color: packet_color,
                    size: 0.011,
                    speed: 0.0,
                    _pad0: 0.0,
                    _pad1: 0.0,
                });
            }
        }
    }

    // Orbital Data Center hovering at R = 1.15 when unlocked
    if simulation.orbital_dc.unlocked {
        add_tangent_ring(
            &mut out.lines,
            139.7 + (elapsed * 6.0) % 360.0,
            35.6,
            1.15,
            0.028,
            [0.1, 1.8, 2.2, 1.0],
            24,
            3.0,
        );
    }

    out
}

fn add_hex_pylon_mesh(
    out: &mut Vec<GlobeVertex>,
    lon: f32,
    lat: f32,
    base_radius: f32,
    height: f32,
    base_r: f32,
    accent: [f32; 4],
) {
    let n = geo_to_vec3(lon, lat, 1.0);
    let up = if n[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let t1 = normalize3(cross3(up, n));
    let t2 = cross3(n, t1);
    let base_c = scale3(n, base_radius);
    let top_c = scale3(n, base_radius + height);
    let top_r = base_r * 0.45;
    let body_color = [0.04, 0.05, 0.08, 1.0];

    let sides = 6;
    for i in 0..sides {
        let a0 = (i as f32 / sides as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / sides as f32) * std::f32::consts::TAU;
        let dir0 = add3(scale3(t1, a0.cos()), scale3(t2, a0.sin()));
        let dir1 = add3(scale3(t1, a1.cos()), scale3(t2, a1.sin()));
        let b0 = add3(base_c, scale3(dir0, base_r));
        let b1 = add3(base_c, scale3(dir1, base_r));
        let u0 = add3(top_c, scale3(dir0, top_r));
        let u1 = add3(top_c, scale3(dir1, top_r));
        let fnrm = normalize3(add3(dir0, dir1));

        // Side bevel quad
        out.push(vtx(b0, fnrm, body_color, 0.0, 1.0, 4.0));
        out.push(vtx(b1, fnrm, body_color, 0.0, 1.0, 4.0));
        out.push(vtx(u1, fnrm, accent, 1.0, 1.0, 4.0));
        out.push(vtx(b0, fnrm, body_color, 0.0, 1.0, 4.0));
        out.push(vtx(u1, fnrm, accent, 1.0, 1.0, 4.0));
        out.push(vtx(u0, fnrm, accent, 1.0, 1.0, 4.0));

        // Glowing top cap triangle
        out.push(vtx(top_c, n, accent, 1.0, 1.0, 4.0));
        out.push(vtx(u0, n, accent, 1.0, 1.0, 4.0));
        out.push(vtx(u1, n, accent, 1.0, 1.0, 4.0));
    }
}

fn add_slerp_arc(
    out: &mut Vec<GlobeVertex>,
    src: (f32, f32),
    dst: (f32, f32),
    color: [f32; 4],
    intensity: f32,
    feature: f32,
) {
    let a = geo_to_vec3(src.0, src.1, 1.0);
    let b = geo_to_vec3(dst.0, dst.1, 1.0);
    let arc_angle = dot3(a, b).clamp(-1.0, 1.0).acos();
    let segments = 36;
    for i in 0..segments {
        let t0 = i as f32 / segments as f32;
        let t1 = (i + 1) as f32 / segments as f32;
        let r0 = 1.004 + 0.08 * (std::f32::consts::PI * t0).sin() * arc_angle;
        let r1 = 1.004 + 0.08 * (std::f32::consts::PI * t1).sin() * arc_angle;
        let n0 = slerp_unit(a, b, t0);
        let n1 = slerp_unit(a, b, t1);
        out.push(vtx(scale3(n0, r0), n0, color, t0, intensity, feature));
        out.push(vtx(scale3(n1, r1), n1, color, t1, intensity, feature));
    }
}

fn add_tangent_ring(
    out: &mut Vec<GlobeVertex>,
    lon: f32,
    lat: f32,
    radius: f32,
    ang_radius: f32,
    color: [f32; 4],
    segments: usize,
    feature: f32,
) {
    let n = geo_to_vec3(lon, lat, 1.0);
    let up = if n[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let t1 = normalize3(cross3(up, n));
    let t2 = cross3(n, t1);
    let center = scale3(n, radius);
    for i in 0..segments {
        let a0 = (i as f32 / segments as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segments as f32) * std::f32::consts::TAU;
        let p0 = add3(
            center,
            scale3(add3(scale3(t1, a0.cos()), scale3(t2, a0.sin())), ang_radius),
        );
        let p1 = add3(
            center,
            scale3(add3(scale3(t1, a1.cos()), scale3(t2, a1.sin())), ang_radius),
        );
        out.push(vtx(p0, n, color, i as f32 / segments as f32, 1.0, feature));
        out.push(vtx(
            p1,
            n,
            color,
            (i + 1) as f32 / segments as f32,
            1.0,
            feature,
        ));
    }
}

fn add_orbital_ring(
    out: &mut Vec<GlobeVertex>,
    lon: f32,
    lat: f32,
    radius: f32,
    angular_radius: f32,
    color: [f32; 4],
    segments: usize,
    phase: f32,
    tilt: f32,
) {
    let normal = geo_to_vec3(lon, lat, 1.0);
    let up = if normal[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let tangent = normalize3(cross3(up, normal));
    let bitangent = cross3(normal, tangent);
    let tilted_bitangent = normalize3(add3(
        scale3(bitangent, tilt.cos()),
        scale3(normal, tilt.sin()),
    ));
    let center = scale3(normal, radius);
    for index in 0..segments {
        let angle0 = index as f32 / segments as f32 * std::f32::consts::TAU + phase;
        let angle1 = (index + 1) as f32 / segments as f32 * std::f32::consts::TAU + phase;
        let point = |angle: f32| {
            add3(
                center,
                scale3(
                    add3(
                        scale3(tangent, angle.cos()),
                        scale3(tilted_bitangent, angle.sin()),
                    ),
                    angular_radius,
                ),
            )
        };
        out.push(vtx(
            point(angle0),
            normal,
            color,
            index as f32 / segments as f32,
            1.0,
            4.0,
        ));
        out.push(vtx(
            point(angle1),
            normal,
            color,
            (index + 1) as f32 / segments as f32,
            1.0,
            4.0,
        ));
    }
}

fn vtx(
    position: [f32; 3],
    normal: [f32; 3],
    color: [f32; 4],
    along: f32,
    intensity: f32,
    feature: f32,
) -> GlobeVertex {
    GlobeVertex {
        position,
        normal,
        color,
        along,
        intensity,
        feature,
        _pad: 0.0,
    }
}

pub const STARFIELD_SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
    visual: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> Out {
    var pts = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    var out: Out;
    out.pos = vec4<f32>(pts[vid], 0.9999, 1.0);
    out.ndc = pts[vid];
    return out;
}

fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let far_clip = u.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let dir = normalize(far_clip.xyz / max(far_clip.w, 1e-4) - u.camera_pos.xyz);
    let cell = dir * 460.0;
    let grid = floor(cell);
    let h = hash31(grid);
    var star = vec3<f32>(0.0);
    let density = clamp(u.visual.y, 0.0, 1.0);
    let threshold = 1.0 - density * 0.004;
    if h > threshold {
        let local = fract(cell.xy);
        let center = vec2<f32>(
            hash31(grid + vec3<f32>(17.0, 31.0, 47.0)),
            hash31(grid + vec3<f32>(59.0, 23.0, 11.0))
        );
        let pixel_delta = (local - center) / max(fwidth(cell.xy), vec2<f32>(1e-5));
        let distance_px = length(pixel_delta);
        let seed = hash31(grid + vec3<f32>(5.0, 13.0, 29.0));
        let radius_px = mix(0.5, 1.8, seed);
        let coverage = 1.0 - smoothstep(radius_px * 0.7, radius_px * 1.7, distance_px);
        let gaussian = exp(-0.5 * pow(distance_px / max(radius_px, 1e-3), 2.0));
        let twinkle = select(
            1.0,
            0.82 + 0.18 * sin(u.params.x * 1.4 + seed * 6.28318),
            u.visual.z < 0.5
        );
        let warmth = hash31(grid + vec3<f32>(41.0, 7.0, 19.0));
        let cool_white = vec3<f32>(0.72, 0.86, 1.0);
        let warm_white = vec3<f32>(1.0, 0.84, 0.68);
        let slate = vec3<f32>(0.48, 0.59, 0.78);
        let tint = mix(
            mix(slate, warm_white, smoothstep(0.55, 0.85, warmth)),
            cool_white,
            smoothstep(0.35, 0.8, warmth)
        );
        let mag = (0.35 + 0.65 * smoothstep(threshold, 1.0, h))
            * coverage * gaussian * twinkle;
        star = tint * mag * 0.82;
    }
    let space = vec3<f32>(0.0022, 0.0034, 0.0078);
    return vec4<f32>(space + star, 1.0);
}
"#;

pub const GLOBE_SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct In {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) along: f32,
    @location(4) intensity: f32,
    @location(5) feature: f32,
};

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) along: f32,
    @location(4) intensity: f32,
    @location(5) feature: f32,
};

@vertex
fn vs_main(in: In) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.normal = normalize(in.normal);
    out.color = in.color;
    out.along = in.along;
    out.intensity = in.intensity;
    out.feature = in.feature;
    return out;
}

fn d_ggx(ndh: f32, rough: f32) -> f32 {
    let a = rough * rough;
    let a2 = a * a;
    let d = ndh * ndh * (a2 - 1.0) + 1.0;
    return a2 / max(3.1415926 * d * d, 1e-4);
}

fn g_schlick(ndv: f32, ndl: f32, rough: f32) -> f32 {
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    let gv = ndv / max(ndv * (1.0 - k) + k, 1e-4);
    let gl = ndl / max(ndl * (1.0 - k) + k, 1e-4);
    return gv * gl;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    var n = normalize(in.normal);
    let v = normalize(u.camera_pos.xyz - in.world_pos);
    let l = normalize(u.sun_dir.xyz);
    let ndl_raw = dot(n, l);
    let ndl = max(ndl_raw, 0.0);
    let day = smoothstep(-0.14, 0.25, ndl_raw);

    var rgb = in.color.rgb;
    var alpha = in.color.a;

    if in.feature < 0.5 {
        // Step 3 & 5: Ocean PBR (roughness 0.18, micro-wave normal perturbation, GGX sun glint)
        let wave = sin(in.world_pos.x * 90.0 + u.params.x * 0.9) * cos(in.world_pos.z * 90.0 - u.params.x * 0.7);
        n = normalize(n + vec3<f32>(wave * 0.018, 0.0, wave * 0.018));
        let h = normalize(l + v);
        let ndh = max(dot(n, h), 0.0);
        let ndv = max(dot(n, v), 0.001);
        let roughness = 0.18;
        let metallic = 0.08;
        let d = d_ggx(ndh, roughness);
        let g = g_schlick(ndv, max(ndl, 0.001), roughness);
        let f0 = mix(vec3<f32>(0.04), rgb, metallic);
        let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
        let spec = f * (d * g / max(4.0 * ndv * max(ndl, 0.001), 0.001));
        let terminator_soft = smoothstep(-0.02, 0.22, ndl_raw);
        let glint = spec * terminator_soft * 0.42;
        rgb = rgb * (1.0 - metallic) * (0.28 + 0.85 * day)
            + vec3<f32>(0.02, 0.12, 0.24) * pow(1.0 - max(dot(n, v), 0.0), 4.0) * 0.35
            + glint * ndl;
    } else if in.feature < 2.5 {
        // Step 3: Land & Coastlines PBR (matte dark slate, high roughness 0.88)
        let h = normalize(l + v);
        let roughness = 0.88;
        let metallic = 0.02;
        let ndv = max(dot(n, v), 0.001);
        let d = d_ggx(max(dot(n, h), 0.0), roughness);
        let g = g_schlick(ndv, max(ndl, 0.001), roughness);
        let f0 = mix(vec3<f32>(0.04), rgb, metallic);
        let f = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(h, v), 0.0), 5.0);
        let spec = f * (d * g / max(4.0 * ndv * max(ndl, 0.001), 0.001));
        rgb = rgb * (1.0 - metallic) * (0.38 + 0.9 * day)
            + vec3<f32>(0.0015, 0.0025, 0.008) * (1.0 - day)
            + spec * ndl;
    } else if in.feature < 3.5 {
        // 3D Great-circle subsea cables with animated HDR energy pulses
        let pulse = pow(0.5 + 0.5 * sin(in.along * 18.0 - u.params.x * 4.5), 6.0);
        rgb = rgb * (0.55 + 0.95 * in.intensity * pulse);
        alpha = alpha * (0.4 + 0.6 * in.intensity);
    } else {
        // Hard-surface Hub Pylons & Ring Collars (HDR emissive)
        let pulse = 0.82 + 0.18 * sin(u.params.x * 3.5);
        rgb = rgb * (0.35 + 0.65 * day + in.along * 0.9) * pulse;
    }

    return vec4<f32>(rgb, alpha);
}
"#;

pub const CLOUD_AURORA_SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct In {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
};

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

@vertex
fn vs_main(in: In) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.normal = normalize(in.normal);
    return out;
}

fn hash3(p: vec3<f32>) -> f32 {
    return fract(sin(dot(p, vec3<f32>(127.1, 311.7, 74.7))) * 43758.5453);
}

fn noise3(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u2 = f * f * (3.0 - 2.0 * f);
    let n000 = hash3(i + vec3<f32>(0.0, 0.0, 0.0));
    let n100 = hash3(i + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash3(i + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash3(i + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash3(i + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash3(i + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash3(i + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash3(i + vec3<f32>(1.0, 1.0, 1.0));
    let nx00 = mix(n000, n100, u2.x);
    let nx10 = mix(n010, n110, u2.x);
    let nx01 = mix(n001, n101, u2.x);
    let nx11 = mix(n011, n111, u2.x);
    return mix(mix(nx00, nx10, u2.y), mix(nx01, nx11, u2.y), u2.z);
}

fn fbm(p: vec3<f32>) -> f32 {
    var v = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 4; i++) {
        v += amp * noise3(q);
        q *= 2.05;
        amp *= 0.5;
    }
    return v;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let l = normalize(u.sun_dir.xyz);
    let day = smoothstep(-0.1, 0.35, dot(n, l));
    let drift = vec3<f32>(u.params.x * 0.025, 0.0, u.params.x * 0.015);
    let clouds = smoothstep(0.54, 0.78, fbm(n * 4.2 + drift)) * day;

    let latitude = asin(clamp(abs(n.y), 0.0, 1.0));
    let longitude = atan2(n.z, n.x);
    let curtain_a = 1.24 + sin(longitude * 2.4 + u.params.x * 0.11) * 0.045;
    let curtain_b = 1.34 + sin(longitude * 3.1 - u.params.x * 0.08 + 1.2) * 0.035;
    let ribbon_a = exp(-pow((latitude - curtain_a) / 0.028, 2.0));
    let ribbon_b = exp(-pow((latitude - curtain_b) / 0.032, 2.0));
    let polar_fade = 1.0 - smoothstep(1.40, 1.56, latitude);
    let aurora = clamp((ribbon_a + ribbon_b) * polar_fade, 0.0, 1.0)
        * (0.48 + 0.52 * (1.0 - day));

    let col = vec3<f32>(0.75, 0.85, 0.98) * clouds * 0.22
        + vec3<f32>(0.08, 0.48, 0.86) * aurora * 0.26;
    let alpha = clamp(clouds * 0.24 + aurora * 0.18, 0.0, 0.32);
    return vec4<f32>(col, alpha);
}
"#;

pub const INSTANCE_SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct InstIn {
    @builtin(vertex_index) vid: u32,
    @location(0) world_pos: vec3<f32>,
    @location(1) kind: f32,
    @location(2) dir_or_normal: vec3<f32>,
    @location(3) phase: f32,
    @location(4) color: vec4<f32>,
    @location(5) size: f32,
    @location(6) speed: f32,
};

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) kind: f32,
    @location(3) phase: f32,
};

@vertex
fn vs_main(in: InstIn) -> Out {
    var quad = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0)
    );
    let corner = quad[in.vid];
    var pos = in.world_pos;
    var vis = 1.0;

    if in.kind < 0.5 {
        // City lights: only glow on the night side!
        let ndl = dot(normalize(in.dir_or_normal), normalize(u.sun_dir.xyz));
        vis = 1.0 - smoothstep(-0.22, 0.12, ndl);
    } else if in.kind < 2.0 {
        // Low-orbit satellites rotating around tilted orbital plane axis
        let axis = normalize(in.dir_or_normal);
        let angle = u.params.x * in.speed + in.phase;
        let c = cos(angle);
        let s = sin(angle);
        pos = pos * c + cross(axis, pos) * s + axis * dot(axis, pos) * (1.0 - c);
    }

    let to_cam = normalize(u.camera_pos.xyz - pos);
    let up_ref = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(to_cam.y) > 0.92);
    let right = normalize(cross(up_ref, to_cam));
    let up = cross(to_cam, right);
    let world_corner = pos + (right * corner.x + up * corner.y) * in.size;

    var out: Out;
    out.pos = u.view_proj * vec4<f32>(world_corner, 1.0);
    out.uv = corner;
    out.color = vec4<f32>(in.color.rgb * vis, in.color.a * vis);
    out.kind = in.kind;
    out.phase = in.phase;
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let d = length(in.uv);
    let falloff = exp(-d * d * 3.8) * (1.0 - smoothstep(0.2, 1.0, d));
    let city_twinkle = select(1.0, 0.78 + 0.22 * sin(u.params.x * 1.8 + in.phase * 6.28318), in.kind < 0.5);
    return vec4<f32>(in.color.rgb * falloff * city_twinkle, in.color.a * falloff);
}
"#;

pub const ATMOS_SHADER: &str = r#"
struct Uniforms {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    sun_dir: vec4<f32>,
    params: vec4<f32>,
    visual: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: Uniforms;

struct In {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
};

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
};

@vertex
fn vs_main(in: In) -> Out {
    var out: Out;
    out.pos = u.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.normal = normalize(in.normal);
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let n = normalize(in.normal);
    let v = normalize(u.camera_pos.xyz - in.world_pos);
    let l = normalize(u.sun_dir.xyz);
    let ndv = clamp(dot(n, v), 0.0, 1.0);
    let fresnel = pow(1.0 - ndv, 4.0);
    let outer_falloff = smoothstep(0.0, 0.16, ndv);
    let sun_lit = smoothstep(-0.3, 0.5, dot(n, l));
    let cyan = vec3<f32>(0.035, 0.32, 0.55);
    let violet = vec3<f32>(0.12, 0.035, 0.28);
    let col = mix(violet, cyan, sun_lit);
    let intensity = clamp(u.visual.x, 0.0, 0.8);
    let scatter = fresnel * outer_falloff * intensity;
    return vec4<f32>(col * scatter, scatter);
}
"#;

pub const BLOOM_THRESHOLD_SHADER: &str = r#"
@group(0) @binding(0) var hdr_tex: texture_2d<f32>;
@group(0) @binding(1) var hdr_samp: sampler;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> Out {
    let pts = array<vec2<f32>, 3>(vec2<f32>(-1.0, 1.0), vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0));
    var out: Out;
    out.pos = vec4<f32>(pts[vid], 0.0, 1.0);
    out.uv = vec2<f32>((pts[vid].x + 1.0) * 0.5, (1.0 - pts[vid].y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let col = textureSample(hdr_tex, hdr_samp, in.uv).rgb;
    let lum = dot(col, vec3<f32>(0.2126, 0.7152, 0.0722));
    let bright = max(col * smoothstep(0.65, 1.25, lum), vec3<f32>(0.0));
    return vec4<f32>(bright, 1.0);
}
"#;

pub const BLOOM_BLUR_SHADER: &str = r#"
@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_samp: sampler;
@group(0) @binding(2) var<uniform> dir: vec4<f32>;

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> Out {
    let pts = array<vec2<f32>, 3>(vec2<f32>(-1.0, 1.0), vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0));
    var out: Out;
    out.pos = vec4<f32>(pts[vid], 0.0, 1.0);
    out.uv = vec2<f32>((pts[vid].x + 1.0) * 0.5, (1.0 - pts[vid].y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(src_tex));
    let step = dir.xy * texel;
    let w = array<f32, 5>(0.227027, 0.1945946, 0.1216216, 0.054054, 0.016216);
    var acc = textureSample(src_tex, src_samp, in.uv).rgb * w[0];
    for (var i = 1; i < 5; i++) {
        let off = step * f32(i) * 1.35;
        acc += textureSample(src_tex, src_samp, in.uv + off).rgb * w[i];
        acc += textureSample(src_tex, src_samp, in.uv - off).rgb * w[i];
    }
    return vec4<f32>(acc, 1.0);
}
"#;

pub const COMPOSITE_SHADER: &str = r#"
@group(0) @binding(0) var hdr_tex: texture_2d<f32>;
@group(0) @binding(1) var bloom_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> params: vec4<f32>; // [motion_blur, is_srgb, time, 0]

struct Out {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> Out {
    let pts = array<vec2<f32>, 3>(vec2<f32>(-1.0, 1.0), vec2<f32>(-1.0, -3.0), vec2<f32>(3.0, 1.0));
    var out: Out;
    out.pos = vec4<f32>(pts[vid], 0.0, 1.0);
    out.uv = vec2<f32>((pts[vid].x + 1.0) * 0.5, (1.0 - pts[vid].y) * 0.5);
    return out;
}

fn aces_filmic(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb(x: vec3<f32>) -> vec3<f32> {
    let low = x * 12.92;
    let high = 1.055 * pow(max(x, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, x <= vec3<f32>(0.0031308));
}

@fragment
fn fs_main(in: Out) -> @location(0) vec4<f32> {
    let blur = params.x;
    var hdr = textureSample(hdr_tex, samp, in.uv).rgb;
    if blur > 0.02 {
        let dir = (in.uv - vec2<f32>(0.5, 0.5)) * blur * 0.012;
        hdr = hdr * 0.5
            + textureSample(hdr_tex, samp, in.uv - dir).rgb * 0.25
            + textureSample(hdr_tex, samp, in.uv + dir).rgb * 0.25;
    }
    let bloom = textureSample(bloom_tex, samp, in.uv).rgb;
    var col = hdr + bloom * 0.68;
    // Deep-navy shadow lift + ACES Filmic tone mapping + gentle OLED S-curve
    col = aces_filmic(col + vec3<f32>(0.0012, 0.0018, 0.0038));
    col = mix(col, col * col * (3.0 - 2.0 * col), 0.16);
    let vig = 1.0 - dot(in.uv - vec2<f32>(0.5), in.uv - vec2<f32>(0.5)) * 0.35;
    col *= clamp(vig, 0.72, 1.0);
    // Micro-dither to eliminate dark sky banding
    let dither = (fract(sin(dot(in.pos.xy, vec2<f32>(12.9898, 78.233))) * 43758.5453) - 0.5) / 255.0;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    if params.y < 0.5 {
        col = linear_to_srgb(col);
    }
    return vec4<f32>(col, 1.0);
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    fn validate_wgsl(source: &str, label: &str) {
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{label} WGSL parse failed: {e:?}"));
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .unwrap_or_else(|e| panic!("{label} WGSL validation failed: {e:?}"));
    }

    #[test]
    fn globe_wgsl_shaders_are_valid() {
        validate_wgsl(STARFIELD_SHADER, "STARFIELD_SHADER");
        validate_wgsl(GLOBE_SHADER, "GLOBE_SHADER");
        validate_wgsl(CLOUD_AURORA_SHADER, "CLOUD_AURORA_SHADER");
        validate_wgsl(INSTANCE_SHADER, "INSTANCE_SHADER");
        validate_wgsl(ATMOS_SHADER, "ATMOS_SHADER");
        validate_wgsl(BLOOM_THRESHOLD_SHADER, "BLOOM_THRESHOLD_SHADER");
        validate_wgsl(BLOOM_BLUR_SHADER, "BLOOM_BLUR_SHADER");
        validate_wgsl(COMPOSITE_SHADER, "COMPOSITE_SHADER");
    }

    #[test]
    fn geo_to_vec3_maps_to_unit_sphere_and_ray_pick_hits_tokyo() {
        let tokyo = geo_to_vec3(139.69, 35.69, 1.0);
        let len = (tokyo[0] * tokyo[0] + tokyo[1] * tokyo[1] + tokyo[2] * tokyo[2]).sqrt();
        assert!((len - 1.0).abs() < 1e-4);

        let mut cam = GlobeCamera::default();
        cam.auto_rotate = false;
        cam.focus_region(RegionId::TokyoHq);
        for _ in 0..120 {
            cam.advance(0.05);
        }
        let cursor = PhysicalPosition::new(640.0, 360.0);
        let picked = cam.node_at(cursor, [1280, 720]);
        assert_eq!(
            picked,
            Some(RegionId::TokyoHq),
            "camera yaw/pitch: {}/{}, geo: {:?}",
            cam.yaw.to_degrees(),
            cam.pitch.to_degrees(),
            cam.geo_at(cursor, [1280, 720])
        );
        let (latitude, longitude) = cam.geo_at(cursor, [1280, 720]).expect("globe ray hits");
        assert!((latitude - 35.68).abs() < 0.1, "picked latitude {latitude}");
        assert!(
            (longitude - 139.69).abs() < 0.1,
            "picked longitude {longitude}; camera yaw {}",
            cam.yaw.to_degrees()
        );
    }

    #[test]
    fn right_click_on_globe_captures_site_but_right_drag_does_not() {
        let mut camera = GlobeCamera::default();
        camera.auto_rotate = false;
        camera.focus_region(RegionId::TokyoHq);
        for _ in 0..120 {
            camera.advance(0.05);
        }
        camera.cursor = PhysicalPosition::new(640.0, 360.0);
        camera.right_dragging = true;
        camera.finish_right_pointer([1280, 720], true);
        assert!(camera.take_right_click_location().is_some());

        camera.right_dragging = true;
        camera.right_dragged = true;
        camera.finish_right_pointer([1280, 720], true);
        assert!(camera.take_right_click_location().is_none());

        camera.finish_right_pointer([1280, 720], true);
        assert!(camera.take_right_click_location().is_none());

        camera.finish_right_pointer([1280, 720], false);
        assert!(camera.take_right_click_location().is_none());
    }

    #[test]
    fn fiber_traffic_color_transitions_from_blue_to_cyan_to_violet() {
        let idle = cable_traffic_color(0.0);
        let busy = cable_traffic_color(2.2);
        let peak = cable_traffic_color(4.0);

        assert!(idle[2] > idle[0] && idle[2] > idle[1]);
        assert!(busy[1] > busy[0] && busy[2] > busy[0]);
        assert!(peak[0] > peak[1] && peak[2] > peak[1]);
        assert_eq!(cable_traffic_color(f32::NAN), idle);
    }

    #[test]
    fn reduce_motion_disables_rotation_inertia_and_camera_easing() {
        let mut camera = GlobeCamera::default();
        camera.set_reduce_motion(true);
        camera.focus_region(RegionId::Europe);
        camera.advance(0.016);

        assert!(!camera.auto_rotate);
        assert!(!camera.easing);
        assert_eq!(camera.motion_blur_strength(), 0.0);
        assert_eq!(camera.yaw, RegionId::Europe.spec().longitude.to_radians());
    }

    #[test]
    fn static_globe_geometry_contains_natural_earth_continents_and_instances() {
        let geo = build_static_globe_geometry();
        assert!(!geo.ocean_vertices.is_empty());
        assert!(!geo.land_vertices.is_empty());
        assert!(!geo.border_vertices.is_empty());
        assert!(!geo.cloud_vertices.is_empty());
        assert!(!geo.atmos_vertices.is_empty());
        assert!(geo.city_instances.len() >= 2_000);
        assert_eq!(geo.satellite_instances.len(), 64 * 3);
        assert_eq!(
            geo.satellite_instances
                .iter()
                .filter(|instance| instance.kind == 1.5)
                .count(),
            64 * 2
        );
        assert_eq!(std::mem::size_of::<InstanceData>(), 64);
        assert!(geo
            .city_instances
            .iter()
            .chain(&geo.satellite_instances)
            .all(|instance| instance
                .world_pos
                .iter()
                .chain(instance.dir_or_normal.iter())
                .chain(instance.color.iter())
                .all(|component| component.is_finite())));
    }

    #[test]
    fn procedural_spheres_have_outward_winding_for_depth_culling() {
        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        build_uv_sphere(&mut vertices, &mut indices, 1.0, 24, 12, [1.0; 4]);
        let equator_triangle = (6 * 24 + 8) * 6;
        let [a, b, c] = [
            vertices[indices[equator_triangle] as usize].position,
            vertices[indices[equator_triangle + 1] as usize].position,
            vertices[indices[equator_triangle + 2] as usize].position,
        ];
        let normal = cross3(sub3(b, a), sub3(c, a));
        let center = scale3(add3(add3(a, b), c), 1.0 / 3.0);
        assert!(dot3(normal, center) > 0.0);
    }

    #[test]
    fn dynamic_hubs_and_cables_produce_surface_meshes_and_packet_instances() {
        let mut simulation = Simulation::new();
        simulation.credits = 1_000_000_000.0;
        simulation.reputation = 1_000_000;
        simulation
            .unlock(RegionId::EastAsia)
            .expect("the second hub can be unlocked");
        simulation
            .unlock(RegionId::Europe)
            .expect("a third hub can be unlocked");
        simulation
            .build_subsea_cable(RegionId::TokyoHq, RegionId::Europe)
            .expect("an arbitrary private cable can be built");

        let geometry = build_dynamic_globe_geometry(&simulation, MapOverlay::Overview, 5.0, 1.0);
        assert!(!geometry.meshes.is_empty());
        assert!(!geometry.lines.is_empty());
        assert!(geometry.instances.len() >= 13);
        assert!(geometry
            .meshes
            .iter()
            .chain(&geometry.lines)
            .all(|vertex| vertex
                .position
                .iter()
                .chain(vertex.color.iter())
                .all(|component| component.is_finite())));
    }
}
