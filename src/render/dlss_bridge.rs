use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpscalingMode {
    Native,
    DlssQuality,
    DlssBalanced,
    DlssPerformance,
    Spatial,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DlssCapabilities {
    pub available: bool,
    pub frame_generation: bool,
    pub reflex: bool,
}

pub fn capabilities() -> DlssCapabilities {
    #[cfg(feature = "dlss")]
    {
        DlssCapabilities::default()
    }
    #[cfg(not(feature = "dlss"))]
    {
        DlssCapabilities::default()
    }
}

pub fn resolve_mode(requested: UpscalingMode) -> UpscalingMode {
    match requested {
        UpscalingMode::DlssQuality
        | UpscalingMode::DlssBalanced
        | UpscalingMode::DlssPerformance
            if !capabilities().available =>
        {
            UpscalingMode::Spatial
        }
        mode => mode,
    }
}

pub fn effective_render_scale(requested: UpscalingMode, render_scale: f32) -> f32 {
    let scale = if render_scale.is_finite() {
        render_scale.clamp(0.5, 1.0)
    } else {
        1.0
    };
    match requested {
        UpscalingMode::DlssQuality => scale.min(0.67),
        UpscalingMode::DlssBalanced => scale.min(0.58),
        UpscalingMode::DlssPerformance => scale.min(0.5),
        UpscalingMode::Native | UpscalingMode::Spatial => scale,
    }
}

#[cfg(test)]
mod tests {
    use super::{effective_render_scale, resolve_mode, UpscalingMode};

    #[test]
    fn unavailable_dlss_modes_use_spatial_fallback_and_quality_scales() {
        assert_eq!(
            resolve_mode(UpscalingMode::DlssQuality),
            UpscalingMode::Spatial
        );
        assert!((effective_render_scale(UpscalingMode::DlssQuality, 1.0) - 0.67).abs() < 0.001);
        assert!((effective_render_scale(UpscalingMode::DlssBalanced, 1.0) - 0.58).abs() < 0.001);
        assert!((effective_render_scale(UpscalingMode::DlssPerformance, 1.0) - 0.5).abs() < 0.001);
    }
}
