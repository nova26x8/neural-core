use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GraphicsApi {
    #[default]
    Auto,
    DirectX12,
    Vulkan,
    OpenGL,
    DirectX11Fallback,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    OledCrimsonPurple,
    CyberTeal,
    EmeraldMatrix,
    AmberIndustrial,
    HighContrast,
}

impl Theme {
    pub const ALL: [Self; 5] = [
        Self::OledCrimsonPurple,
        Self::CyberTeal,
        Self::EmeraldMatrix,
        Self::AmberIndustrial,
        Self::HighContrast,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::OledCrimsonPurple => "OLED Crimson-Purple",
            Self::CyberTeal => "Cyber Teal",
            Self::EmeraldMatrix => "Emerald Matrix",
            Self::AmberIndustrial => "Amber Industrial",
            Self::HighContrast => "High-Contrast",
        }
    }

    pub const fn accent(self) -> [u8; 3] {
        match self {
            Self::OledCrimsonPurple => [124, 58, 237],
            Self::CyberTeal => [34, 211, 238],
            Self::EmeraldMatrix => [52, 211, 153],
            Self::AmberIndustrial => [245, 158, 11],
            Self::HighContrast => [255, 255, 0],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DisplayMode {
    #[default]
    Windowed,
    Borderless,
    Exclusive,
}

impl DisplayMode {
    pub const ALL: [Self; 3] = [Self::Windowed, Self::Borderless, Self::Exclusive];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Windowed => "Windowed",
            Self::Borderless => "Borderless Fullscreen",
            Self::Exclusive => "Exclusive Fullscreen",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resolution {
    #[default]
    R1280x720,
    R1600x900,
    R1920x1080,
    R2560x1440,
    R3840x2160,
}

impl Resolution {
    pub const ALL: [Self; 5] = [
        Self::R1280x720,
        Self::R1600x900,
        Self::R1920x1080,
        Self::R2560x1440,
        Self::R3840x2160,
    ];

    pub const fn dimensions(self) -> (u32, u32) {
        match self {
            Self::R1280x720 => (1280, 720),
            Self::R1600x900 => (1600, 900),
            Self::R1920x1080 => (1920, 1080),
            Self::R2560x1440 => (2560, 1440),
            Self::R3840x2160 => (3840, 2160),
        }
    }

    pub fn safe_dimensions(self, work_area: (u32, u32)) -> (u32, u32) {
        let (width, height) = self.dimensions();
        let max_width = work_area.0.max(900);
        let max_height = work_area.1.saturating_sub(80).max(600);
        (width.min(max_width), height.min(max_height))
    }

    pub fn label(self) -> String {
        let (width, height) = self.dimensions();
        format!("{width} × {height}")
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FpsCap {
    Fps30,
    #[default]
    Fps60,
    Fps90,
    Fps120,
    Fps144,
    Unlimited,
}

impl FpsCap {
    pub const ALL: [Self; 6] = [
        Self::Fps30,
        Self::Fps60,
        Self::Fps90,
        Self::Fps120,
        Self::Fps144,
        Self::Unlimited,
    ];

    pub const fn fps(self) -> Option<u32> {
        match self {
            Self::Fps30 => Some(30),
            Self::Fps60 => Some(60),
            Self::Fps90 => Some(90),
            Self::Fps120 => Some(120),
            Self::Fps144 => Some(144),
            Self::Unlimited => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Fps30 => "30 FPS",
            Self::Fps60 => "60 FPS",
            Self::Fps90 => "90 FPS",
            Self::Fps120 => "120 FPS",
            Self::Fps144 => "144 FPS",
            Self::Unlimited => "Unlimited",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct AiModelEndpoint {
    pub path: String,
    pub model: String,
    pub size_gb: f32,
}

impl Default for AiModelEndpoint {
    fn default() -> Self {
        Self {
            path: String::new(),
            model: String::new(),
            size_gb: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct AiModelsConfig {
    pub advisor: AiModelEndpoint,
    pub rivals: AiModelEndpoint,
}

impl Default for AiModelsConfig {
    fn default() -> Self {
        Self {
            advisor: AiModelEndpoint {
                path: "models/advisor.gguf".to_owned(),
                model: "Qwen3-1.7B-Q4_K_M.gguf".to_owned(),
                size_gb: 1.11,
            },
            rivals: AiModelEndpoint {
                path: "models/rivals.gguf".to_owned(),
                model: "Qwen2.5-3B-Q4_K_M.gguf".to_owned(),
                size_gb: 1.93,
            },
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct GameConfig {
    pub graphics_api: GraphicsApi,
    pub vsync: bool,
    pub display_mode: DisplayMode,
    pub resolution: Resolution,
    pub fps_cap: FpsCap,
    pub render_scale: f32,
    pub ui_scale: f32,
    pub theme: Theme,
    pub colorblind_mode: ColorblindMode,
    pub upscaling_mode: crate::render::dlss_bridge::UpscalingMode,
    pub frame_generation: bool,
    pub reflex_low_latency: bool,
    pub bloom_intensity: f32,
    pub atmosphere_intensity: f32,
    pub star_density: f32,
    pub reduce_motion: bool,
    pub pause_on_focus_loss: bool,
    pub training_hud_pinned: bool,
    pub master_volume: f32,
    pub sfx_volume: f32,
    pub ambient_volume: f32,
    pub alerts_volume: f32,
    pub muted: bool,
    pub active_save_slot: u8,
    pub tutorial_completed: bool,
    pub active_mod_pack: Option<String>,
    pub ai: AiModelsConfig,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorblindMode {
    #[default]
    Off,
    Deuteranopia,
    Protanopia,
    Tritanopia,
}

impl ColorblindMode {
    pub const ALL: [Self; 4] = [
        Self::Off,
        Self::Deuteranopia,
        Self::Protanopia,
        Self::Tritanopia,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Deuteranopia => "Deuteranopia",
            Self::Protanopia => "Protanopia",
            Self::Tritanopia => "Tritanopia",
        }
    }
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            graphics_api: GraphicsApi::Auto,
            vsync: true,
            display_mode: DisplayMode::Windowed,
            resolution: Resolution::R1600x900,
            fps_cap: FpsCap::Fps60,
            render_scale: 1.0,
            ui_scale: 1.0,
            theme: Theme::OledCrimsonPurple,
            colorblind_mode: ColorblindMode::Off,
            upscaling_mode: crate::render::dlss_bridge::UpscalingMode::Native,
            frame_generation: false,
            reflex_low_latency: false,
            bloom_intensity: 0.68,
            atmosphere_intensity: 0.34,
            star_density: 0.35,
            reduce_motion: false,
            pause_on_focus_loss: false,
            training_hud_pinned: false,
            master_volume: 0.8,
            sfx_volume: 0.8,
            ambient_volume: 0.35,
            alerts_volume: 0.85,
            muted: false,
            active_save_slot: 1,
            tutorial_completed: false,
            active_mod_pack: None,
            ai: AiModelsConfig::default(),
        }
    }
}

impl GameConfig {
    pub fn load() -> Result<Self> {
        let path = config_path()?;
        match fs::read_to_string(&path) {
            Ok(contents) => {
                let mut config: Self = toml::from_str(&contents)
                    .with_context(|| format!("Could not parse {}", path.display()))?;
                config.normalize_volumes();
                Ok(config)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let config = Self::default();
                config.save()?;
                Ok(config)
            }
            Err(error) => Err(error).with_context(|| format!("Could not read {}", path.display())),
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = config_path()?;
        let contents = toml::to_string_pretty(self).context("Could not serialize settings")?;
        fs::write(&path, contents).with_context(|| format!("Could not write {}", path.display()))
    }

    pub fn normalize_volumes(&mut self) {
        self.master_volume = normalize_volume(self.master_volume);
        self.sfx_volume = normalize_volume(self.sfx_volume);
        self.ambient_volume = normalize_volume(self.ambient_volume);
        self.alerts_volume = normalize_volume(self.alerts_volume);
        self.active_save_slot = self.active_save_slot.clamp(1, 3);
        self.render_scale = Self::normalize_percentage(self.render_scale, 0.5, 1.0, 1.0);
        self.ui_scale = Self::normalize_percentage(self.ui_scale, 0.75, 1.5, 1.0);
        self.bloom_intensity = Self::normalize_percentage(self.bloom_intensity, 0.0, 1.5, 0.68);
        self.atmosphere_intensity =
            Self::normalize_percentage(self.atmosphere_intensity, 0.0, 0.8, 0.34);
        self.star_density = Self::normalize_percentage(self.star_density, 0.0, 1.0, 0.35);
    }

    fn normalize_percentage(value: f32, minimum: f32, maximum: f32, fallback: f32) -> f32 {
        if value.is_finite() {
            value.clamp(minimum, maximum)
        } else {
            fallback
        }
    }
}

fn normalize_volume(volume: f32) -> f32 {
    if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn config_path() -> Result<PathBuf> {
    Ok(app_data_dir()?.join("config.toml"))
}

pub(crate) fn app_data_dir() -> Result<PathBuf> {
    let executable = std::env::current_exe().context("Could not determine the executable path")?;
    let executable_dir = executable
        .parent()
        .context("The executable path has no parent directory")?;
    let working_dir = std::env::current_dir().ok();
    Ok(select_app_data_dir(executable_dir, working_dir.as_deref()))
}

fn select_app_data_dir(executable_dir: &Path, working_dir: Option<&Path>) -> PathBuf {
    if executable_dir.join("config.toml").is_file() {
        return executable_dir.to_owned();
    }
    if let Some(working_dir) = working_dir {
        if working_dir.join("Cargo.toml").is_file() || working_dir.join("config.toml").is_file() {
            return working_dir.to_owned();
        }
    }
    executable_dir.to_owned()
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    use super::{select_app_data_dir, AiModelsConfig, GameConfig};

    fn test_directory() -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system clock should be after the Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "neural-core-data-path-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("test directory should be created");
        path
    }

    #[test]
    fn packaged_config_directory_wins_over_the_process_working_directory() {
        let root = test_directory();
        let executable_dir = root.join("dist").join("NEURAL_CORE");
        let working_dir = root.join("other");
        fs::create_dir_all(&executable_dir).expect("package directory should be created");
        fs::create_dir_all(&working_dir).expect("working directory should be created");
        fs::write(executable_dir.join("config.toml"), "").expect("package config should exist");
        fs::write(working_dir.join("config.toml"), "").expect("other config should exist");

        assert_eq!(
            select_app_data_dir(&executable_dir, Some(&working_dir)),
            executable_dir
        );

        fs::remove_dir_all(root).expect("test directory should be removed");
    }

    #[test]
    fn cargo_run_uses_the_workspace_directory_when_no_packaged_config_exists() {
        let root = test_directory();
        let executable_dir = root.join("target").join("debug");
        let working_dir = root.join("workspace");
        fs::create_dir_all(&executable_dir).expect("executable directory should be created");
        fs::create_dir_all(&working_dir).expect("workspace directory should be created");
        fs::write(working_dir.join("Cargo.toml"), "").expect("workspace manifest should exist");

        assert_eq!(
            select_app_data_dir(&executable_dir, Some(&working_dir)),
            working_dir
        );

        fs::remove_dir_all(root).expect("test directory should be removed");
    }

    #[test]
    fn volume_settings_are_clamped_and_non_finite_values_are_muted() {
        let mut config = GameConfig {
            master_volume: f32::NAN,
            sfx_volume: 1.5,
            ambient_volume: -0.5,
            ..GameConfig::default()
        };
        config.normalize_volumes();

        assert_eq!(config.master_volume, 0.0);
        assert_eq!(config.sfx_volume, 1.0);
        assert_eq!(config.ambient_volume, 0.0);
    }

    #[test]
    fn graphics_defaults_and_scale_values_are_backward_compatible_and_bounded() {
        let mut config = GameConfig {
            ui_scale: 3.0,
            render_scale: f32::NAN,
            ..GameConfig::default()
        };
        config.normalize_volumes();

        assert_eq!(config.ui_scale, 1.5);
        assert_eq!(config.render_scale, 1.0);
        assert_eq!(config.fps_cap.fps(), Some(60));
        assert_eq!(config.theme.name(), "OLED Crimson-Purple");
        assert_eq!(config.resolution.safe_dimensions((1280, 720)), (1280, 640));
    }

    #[test]
    fn legacy_config_uses_defaults_for_new_graphics_fields() {
        let config: GameConfig = toml::from_str("vsync = true").expect("parse legacy config");

        assert_eq!(config.display_mode, super::DisplayMode::Windowed);
        assert_eq!(config.theme, super::Theme::OledCrimsonPurple);
        assert_eq!(config.ui_scale, 1.0);
        assert_eq!(config.bloom_intensity, 0.68);
        assert_eq!(config.atmosphere_intensity, 0.34);
        assert_eq!(config.star_density, 0.35);
        assert!(!config.reduce_motion);
        assert!(!config.pause_on_focus_loss);
    }

    #[test]
    fn ai_model_defaults_match_the_embedded_advisor_and_rival_models() {
        let models = AiModelsConfig::default();
        assert_eq!(models.advisor.path, "models/advisor.gguf");
        assert_eq!(models.advisor.model, "Qwen3-1.7B-Q4_K_M.gguf");
        assert_eq!(models.advisor.size_gb, 1.11);
        assert_eq!(models.rivals.path, "models/rivals.gguf");
        assert_eq!(models.rivals.model, "Qwen2.5-3B-Q4_K_M.gguf");
        assert_eq!(models.rivals.size_gb, 1.93);
    }

    #[test]
    fn globe_visual_settings_are_clamped_and_non_finite_values_use_defaults() {
        let mut config = GameConfig {
            bloom_intensity: f32::INFINITY,
            atmosphere_intensity: -1.0,
            star_density: 1.4,
            ..GameConfig::default()
        };
        config.normalize_volumes();

        assert_eq!(config.bloom_intensity, 0.68);
        assert_eq!(config.atmosphere_intensity, 0.0);
        assert_eq!(config.star_density, 1.0);
    }
}
