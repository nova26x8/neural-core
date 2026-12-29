use anyhow::{bail, Result};
use serde::{Deserialize, Deserializer, Serialize};

use super::{Simulation, TechKind, BASE_TFLOPS_PER_RACK};

const MAX_QUEUED_JOBS: usize = 5;
const MAX_MODELS: usize = 1_000;
const MAX_LOSS_SAMPLES: usize = 128;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCapability {
    #[default]
    Text,
    Vision,
    Audio,
    Code,
    Reasoning,
    Robotics,
    Scientific,
}

impl ModelCapability {
    pub const ALL: [Self; 7] = [
        Self::Text,
        Self::Vision,
        Self::Audio,
        Self::Code,
        Self::Reasoning,
        Self::Robotics,
        Self::Scientific,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Vision => "Vision",
            Self::Audio => "Audio",
            Self::Code => "Code",
            Self::Reasoning => "Reasoning",
            Self::Robotics => "Robotics",
            Self::Scientific => "Scientific",
        }
    }

    const fn benchmark_bonus(self) -> u16 {
        match self {
            Self::Text => 20,
            Self::Vision => 24,
            Self::Audio => 28,
            Self::Code => 42,
            Self::Reasoning => 48,
            Self::Robotics => 36,
            Self::Scientific => 45,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum LegacyModelArchetype {
    #[default]
    Text,
    Vision,
    Multimodal,
    Audio,
    Code,
    Reasoning,
    Robotics,
    Scientific,
}

impl LegacyModelArchetype {
    fn into_capabilities(self) -> Vec<ModelCapability> {
        match self {
            Self::Text => vec![ModelCapability::Text],
            Self::Vision => vec![ModelCapability::Vision],
            Self::Multimodal => vec![
                ModelCapability::Text,
                ModelCapability::Vision,
                ModelCapability::Audio,
            ],
            Self::Audio => vec![ModelCapability::Audio],
            Self::Code => vec![ModelCapability::Code],
            Self::Reasoning => vec![ModelCapability::Reasoning],
            Self::Robotics => vec![ModelCapability::Robotics],
            Self::Scientific => vec![ModelCapability::Scientific],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ModelSynergy {
    AgenticArchitect,
    EmbodiedAi,
    OmniModal,
    DiscoveryEngine,
}

impl ModelSynergy {
    pub const fn name(self) -> &'static str {
        match self {
            Self::AgenticArchitect => "Agentic Architect",
            Self::EmbodiedAi => "Embodied AI",
            Self::OmniModal => "Omni-Modal",
            Self::DiscoveryEngine => "Discovery Engine",
        }
    }

    const fn power_bonus(self) -> f32 {
        match self {
            Self::AgenticArchitect | Self::EmbodiedAi => 0.15,
            Self::OmniModal => 0.20,
            Self::DiscoveryEngine => 0.18,
        }
    }

    const fn valuation_bonus(self) -> f64 {
        match self {
            Self::AgenticArchitect => 0.10,
            Self::EmbodiedAi | Self::OmniModal | Self::DiscoveryEngine => 0.0,
        }
    }

    const fn hardware_value_bonus(self) -> f64 {
        if matches!(self, Self::EmbodiedAi) {
            0.12
        } else {
            0.0
        }
    }

    const fn demand_bonus(self) -> f64 {
        if matches!(self, Self::OmniModal) {
            0.10
        } else {
            0.0
        }
    }

    const fn research_bonus(self) -> f32 {
        if matches!(self, Self::DiscoveryEngine) {
            0.18
        } else {
            0.0
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelArchitecture {
    #[default]
    DenseTransformer,
    MixtureOfExperts,
    StateSpace,
    Diffusion,
}

impl ModelArchitecture {
    pub const ALL: [Self; 4] = [
        Self::DenseTransformer,
        Self::MixtureOfExperts,
        Self::StateSpace,
        Self::Diffusion,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::DenseTransformer => "Dense Transformer",
            Self::MixtureOfExperts => "Mixture-of-Experts",
            Self::StateSpace => "State-Space",
            Self::Diffusion => "Diffusion",
        }
    }

    const fn training_multiplier(self) -> f32 {
        match self {
            Self::DenseTransformer => 1.0,
            Self::MixtureOfExperts => 1.55,
            Self::StateSpace => 0.85,
            Self::Diffusion => 1.25,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetQuality {
    #[default]
    WebScrape,
    CuratedAcademic,
    SyntheticSelfPlay,
    LicensedEnterprise,
}

impl DatasetQuality {
    pub const ALL: [Self; 4] = [
        Self::WebScrape,
        Self::CuratedAcademic,
        Self::SyntheticSelfPlay,
        Self::LicensedEnterprise,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::WebScrape => "Web Scrape",
            Self::CuratedAcademic => "Curated Academic",
            Self::SyntheticSelfPlay => "Synthetic Self-Play",
            Self::LicensedEnterprise => "Licensed Enterprise",
        }
    }

    const fn training_multiplier(self) -> f32 {
        match self {
            Self::WebScrape => 0.85,
            Self::CuratedAcademic => 1.15,
            Self::SyntheticSelfPlay => 1.25,
            Self::LicensedEnterprise => 1.35,
        }
    }

    const fn cost_multiplier(self) -> f64 {
        match self {
            Self::WebScrape => 1.0,
            Self::CuratedAcademic => 1.5,
            Self::SyntheticSelfPlay => 1.35,
            Self::LicensedEnterprise => 1.9,
        }
    }

    const fn quality(self) -> f32 {
        match self {
            Self::WebScrape => 0.58,
            Self::CuratedAcademic => 0.94,
            Self::SyntheticSelfPlay => 0.88,
            Self::LicensedEnterprise => 1.0,
        }
    }

    const fn hallucination_baseline(self) -> f32 {
        match self {
            Self::WebScrape => 0.34,
            Self::CuratedAcademic => 0.16,
            Self::SyntheticSelfPlay => 0.19,
            Self::LicensedEnterprise => 0.10,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelQuantization {
    #[default]
    Fp16,
    Fp8,
    Int4,
    Ternary,
}

impl ModelQuantization {
    pub const ALL: [Self; 4] = [Self::Fp16, Self::Fp8, Self::Int4, Self::Ternary];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Fp16 => "FP16",
            Self::Fp8 => "FP8",
            Self::Int4 => "INT4",
            Self::Ternary => "1-bit Ternary",
        }
    }

    pub const fn throughput_multiplier(self) -> f64 {
        match self {
            Self::Fp16 => 1.0,
            Self::Fp8 => 1.35,
            Self::Int4 => 1.8,
            Self::Ternary => 2.5,
        }
    }

    const fn hallucination_penalty(self) -> f32 {
        match self {
            Self::Fp16 => 0.0,
            Self::Fp8 => 0.02,
            Self::Int4 => 0.07,
            Self::Ternary => 0.18,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FineTuneSpecialization {
    #[default]
    Healthcare,
    Finance,
    Gaming,
}

impl FineTuneSpecialization {
    pub const ALL: [Self; 3] = [Self::Healthcare, Self::Finance, Self::Gaming];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Healthcare => "Healthcare",
            Self::Finance => "Finance",
            Self::Gaming => "Gaming",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatus {
    #[default]
    Queued,
    Training,
    Diverged,
    Ready,
    Archived,
}

impl ModelStatus {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Training => "TRAINING",
            Self::Diverged => "DIVERGED",
            Self::Ready => "READY",
            Self::Archived => "ARCHIVED",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ModelDraft {
    pub name: String,
    pub version: String,
    pub capabilities: Vec<ModelCapability>,
    pub architecture: ModelArchitecture,
    pub parameters_b: f64,
    pub allocation: f32,
    pub dataset: DatasetQuality,
    pub parent_id: Option<u64>,
    pub specialization: Option<FineTuneSpecialization>,
    pub distilled: bool,
}

impl Default for ModelDraft {
    fn default() -> Self {
        Self {
            name: "Astra".to_owned(),
            version: "v1.0".to_owned(),
            capabilities: vec![ModelCapability::Text],
            architecture: ModelArchitecture::DenseTransformer,
            parameters_b: 7.0,
            allocation: 0.25,
            dataset: DatasetQuality::WebScrape,
            parent_id: None,
            specialization: None,
            distilled: false,
        }
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct ModelDraftWire {
    name: String,
    version: String,
    archetype: LegacyModelArchetype,
    capabilities: Option<Vec<ModelCapability>>,
    architecture: ModelArchitecture,
    parameters_b: f64,
    allocation: f32,
    dataset: DatasetQuality,
    parent_id: Option<u64>,
    specialization: Option<FineTuneSpecialization>,
    distilled: bool,
}

impl Default for ModelDraftWire {
    fn default() -> Self {
        let draft = ModelDraft::default();
        Self {
            name: draft.name,
            version: draft.version,
            archetype: LegacyModelArchetype::Text,
            capabilities: None,
            architecture: draft.architecture,
            parameters_b: draft.parameters_b,
            allocation: draft.allocation,
            dataset: draft.dataset,
            parent_id: draft.parent_id,
            specialization: draft.specialization,
            distilled: draft.distilled,
        }
    }
}

impl<'de> Deserialize<'de> for ModelDraft {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let wire = ModelDraftWire::deserialize(deserializer)?;
        let capabilities = normalize_capabilities(
            wire.capabilities
                .unwrap_or_else(|| wire.archetype.into_capabilities()),
        );
        Ok(Self {
            name: wire.name,
            version: wire.version,
            capabilities,
            architecture: wire.architecture,
            parameters_b: wire.parameters_b,
            allocation: wire.allocation,
            dataset: wire.dataset,
            parent_id: wire.parent_id,
            specialization: wire.specialization,
            distilled: wire.distilled,
        })
    }
}

fn normalize_capabilities(capabilities: Vec<ModelCapability>) -> Vec<ModelCapability> {
    let mut unique = Vec::with_capacity(capabilities.len());
    for capability in capabilities {
        if !unique.contains(&capability) {
            unique.push(capability);
        }
    }
    if unique.is_empty() {
        unique.push(ModelCapability::Text);
    }
    unique
}

impl ModelDraft {
    pub(crate) fn synergies(&self) -> Vec<ModelSynergy> {
        let has = |capability| self.capabilities.contains(&capability);
        [
            (
                ModelSynergy::AgenticArchitect,
                has(ModelCapability::Code) && has(ModelCapability::Reasoning),
            ),
            (
                ModelSynergy::EmbodiedAi,
                has(ModelCapability::Vision) && has(ModelCapability::Robotics),
            ),
            (
                ModelSynergy::OmniModal,
                has(ModelCapability::Text)
                    && has(ModelCapability::Vision)
                    && has(ModelCapability::Audio),
            ),
            (
                ModelSynergy::DiscoveryEngine,
                has(ModelCapability::Reasoning) && has(ModelCapability::Scientific),
            ),
        ]
        .into_iter()
        .filter_map(|(synergy, active)| active.then_some(synergy))
        .collect()
    }

    pub fn capability_badge(&self) -> Option<&'static str> {
        match self.capabilities.len() {
            4.. => Some("FRONTIER OMNI"),
            2..=3 => Some("MULTIMODAL"),
            _ => None,
        }
    }

    pub fn capability_summary(&self) -> String {
        self.capabilities
            .iter()
            .map(|capability| capability.name())
            .collect::<Vec<_>>()
            .join(" + ")
    }

    pub fn synergy_summary(&self) -> String {
        self.synergies()
            .iter()
            .map(|synergy| synergy.name())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn power_multiplier(&self) -> f32 {
        let extra_capabilities = self.capabilities.len().saturating_sub(1) as f32;
        1.0 + extra_capabilities * 0.06
            + self
                .synergies()
                .iter()
                .map(|synergy| synergy.power_bonus())
                .sum::<f32>()
    }

    pub fn valuation_multiplier_bonus(&self) -> f64 {
        f64::from(self.power_multiplier() - 1.0)
            + self
                .synergies()
                .iter()
                .map(|synergy| synergy.valuation_bonus())
                .sum::<f64>()
    }

    pub fn demand_multiplier(&self) -> f64 {
        1.0 + self
            .synergies()
            .iter()
            .map(|synergy| synergy.demand_bonus())
            .sum::<f64>()
    }

    pub fn power_score(&self) -> u32 {
        (100.0 * self.power_multiplier()).round() as u32
    }

    pub fn estimated_training_cost(&self) -> f64 {
        training_cost(self)
    }

    pub fn estimated_training_duration(&self) -> f32 {
        training_duration(self) / self.allocation.clamp(0.01, 1.0)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct BenchmarkScores {
    pub coding: u16,
    pub math: u16,
    pub reasoning: u16,
    pub creative: u16,
    pub speed: u16,
}

impl BenchmarkScores {
    fn evaluate(draft: &ModelDraft, quantization: ModelQuantization, rlhf: u16) -> Self {
        let scale = (draft.parameters_b.log2().max(0.0) * 38.0) as u16;
        let capability_score = (draft.capabilities.len().saturating_sub(1) as u16) * 18;
        let synergy_score = (draft
            .synergies()
            .iter()
            .map(|synergy| synergy.power_bonus())
            .sum::<f32>()
            * 100.0) as u16;
        let capability_bonus = capability_score.saturating_add(synergy_score);
        let quality = (draft.dataset.quality() * 90.0) as u16;
        let quant_penalty = (quantization.hallucination_penalty() * 250.0) as u16;
        let specialization = if draft.specialization.is_some() {
            65
        } else {
            0
        };
        Self {
            coding: 480_u16
                .saturating_add(scale)
                .saturating_add(quality)
                .saturating_add(if draft.capabilities.contains(&ModelCapability::Code) {
                    ModelCapability::Code.benchmark_bonus()
                } else {
                    0
                })
                .saturating_add(capability_bonus)
                .saturating_add(specialization)
                .saturating_add(rlhf)
                .saturating_sub(quant_penalty),
            math: 470_u16
                .saturating_add(scale)
                .saturating_add(quality)
                .saturating_add(
                    if draft.capabilities.contains(&ModelCapability::Scientific) {
                        ModelCapability::Scientific.benchmark_bonus()
                    } else {
                        0
                    },
                )
                .saturating_add(capability_bonus)
                .saturating_add(rlhf)
                .saturating_sub(quant_penalty),
            reasoning: 460_u16
                .saturating_add(scale)
                .saturating_add(quality)
                .saturating_add(
                    if draft.capabilities.contains(&ModelCapability::Reasoning) {
                        ModelCapability::Reasoning.benchmark_bonus()
                    } else {
                        0
                    },
                )
                .saturating_add(capability_bonus)
                .saturating_add(rlhf)
                .saturating_sub(quant_penalty),
            creative: 475_u16
                .saturating_add(scale)
                .saturating_add(quality)
                .saturating_add(capability_bonus)
                .saturating_add(specialization)
                .saturating_sub(quant_penalty),
            speed: 450_u16
                .saturating_add(scale / 2)
                .saturating_add(quantization_speed_score(quantization))
                .saturating_add(if draft.architecture == ModelArchitecture::StateSpace {
                    55
                } else {
                    0
                }),
        }
    }

    pub fn average(self) -> u16 {
        ((u32::from(self.coding)
            + u32::from(self.math)
            + u32::from(self.reasoning)
            + u32::from(self.creative)
            + u32::from(self.speed))
            / 5) as u16
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ModelRecord {
    pub id: u64,
    pub draft: ModelDraft,
    pub status: ModelStatus,
    pub progress_seconds: f32,
    pub required_seconds: f32,
    pub elapsed_seconds: f32,
    pub checkpoint_progress: f32,
    pub checkpoint_timer: f32,
    pub checkpoint_count: u32,
    pub divergence_timer: f32,
    pub loss_timer: f32,
    pub loss_curve: Vec<f32>,
    pub learning_rate: f32,
    pub divergence_count: u32,
    pub quantization: ModelQuantization,
    pub context_window_tokens: u32,
    pub hosted: bool,
    pub open_source: bool,
    pub open_source_rewarded: bool,
    pub safety_checked: bool,
    pub archived: bool,
    pub hallucination_rate: f32,
    pub customer_retention: f32,
    pub price_per_million: f32,
    pub elo: u16,
    pub benchmarks: BenchmarkScores,
    pub rlhf_points: u16,
    pub breakthrough_awarded: bool,
    pub pr_check_timer: f32,
}

impl Default for ModelRecord {
    fn default() -> Self {
        Self {
            id: 0,
            draft: ModelDraft::default(),
            status: ModelStatus::Queued,
            progress_seconds: 0.0,
            required_seconds: 60.0,
            elapsed_seconds: 0.0,
            checkpoint_progress: 0.0,
            checkpoint_timer: 0.0,
            checkpoint_count: 0,
            divergence_timer: 0.0,
            loss_timer: 0.0,
            loss_curve: vec![4.0],
            learning_rate: 0.001,
            divergence_count: 0,
            quantization: ModelQuantization::Fp16,
            context_window_tokens: 4_096,
            hosted: false,
            open_source: false,
            open_source_rewarded: false,
            safety_checked: false,
            archived: false,
            hallucination_rate: 0.3,
            customer_retention: 1.0,
            price_per_million: 20.0,
            elo: 0,
            benchmarks: BenchmarkScores::default(),
            rlhf_points: 0,
            breakthrough_awarded: false,
            pr_check_timer: 0.0,
        }
    }
}

impl ModelRecord {
    pub fn power_score(&self) -> u32 {
        (f32::from(self.elo) * self.draft.power_multiplier()).round() as u32
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ModelLab {
    pub models: Vec<ModelRecord>,
    pub active_model_id: Option<u64>,
    pub queue: Vec<u64>,
    pub permanent_tps_bonus: f32,
    pub community_talent: f32,
    next_model_id: u64,
    rng_state: u64,
}

impl Default for ModelLab {
    fn default() -> Self {
        Self {
            models: Vec::new(),
            active_model_id: None,
            queue: Vec::new(),
            permanent_tps_bonus: 0.0,
            community_talent: 0.0,
            next_model_id: 1,
            rng_state: 0xA53C_9E17_9B1D_4A21,
        }
    }
}

#[derive(Clone, Debug)]
pub enum ModelEvent {
    Completed(u64),
    Diverged(u64),
    Checkpoint,
    Breakthrough(u64),
    PrDisaster(u64, f64),
}

impl ModelLab {
    pub fn active(&self) -> Option<&ModelRecord> {
        self.active_model_id.and_then(|id| self.model(id))
    }

    pub fn model(&self, id: u64) -> Option<&ModelRecord> {
        self.models.iter().find(|model| model.id == id)
    }

    pub fn queued_models(&self) -> impl Iterator<Item = &ModelRecord> {
        self.queue.iter().filter_map(|id| self.model(*id))
    }

    pub fn active_allocation(&self) -> f32 {
        self.active()
            .filter(|model| model.status == ModelStatus::Training)
            .map_or(0.0, |model| model.draft.allocation.clamp(0.0, 1.0))
    }

    pub fn trained_count(&self) -> usize {
        self.models
            .iter()
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .count()
    }

    pub fn tps_contribution_multiplier(&self) -> f64 {
        let bonus = self
            .models
            .iter()
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .map(|model| f64::from(model.draft.power_multiplier() - 1.0) * 0.15)
            .sum::<f64>()
            .clamp(0.0, 0.5);
        1.0 + bonus
    }

    pub fn contract_compute_multiplier(&self) -> f32 {
        (1.0 + (self.tps_contribution_multiplier() - 1.0) * 0.75) as f32
    }

    pub fn research_speed_multiplier(&self) -> f32 {
        let bonus = self
            .models
            .iter()
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .flat_map(|model| model.draft.synergies())
            .map(ModelSynergy::research_bonus)
            .sum::<f32>()
            .clamp(0.0, 0.5);
        1.0 + bonus
    }

    pub fn capability_valuation_contribution(&self) -> f64 {
        self.models
            .iter()
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .map(|model| {
                let model_base_value =
                    model.draft.parameters_b.sqrt() * 250.0 + f64::from(model.elo) * 20.0;
                model_base_value * model.draft.valuation_multiplier_bonus()
            })
            .sum()
    }

    pub fn hardware_value_multiplier(&self) -> f64 {
        let bonus = self
            .models
            .iter()
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .flat_map(|model| model.draft.synergies())
            .map(ModelSynergy::hardware_value_bonus)
            .sum::<f64>()
            .clamp(0.0, 0.5);
        1.0 + bonus
    }

    pub fn create_model(&mut self, draft: ModelDraft, credits: &mut f64) -> Result<u64> {
        self.create_model_up_to(draft, credits, 100_000.0)
    }

    pub(super) fn create_model_up_to(
        &mut self,
        draft: ModelDraft,
        credits: &mut f64,
        max_parameters_b: f64,
    ) -> Result<u64> {
        let mut draft = draft;
        draft.capabilities = normalize_capabilities(draft.capabilities);
        if self.models.len() >= MAX_MODELS {
            bail!("The model registry has reached its capacity.");
        }
        let name = draft.name.trim().to_owned();
        let version = draft.version.trim().to_owned();
        if name.is_empty() || name.chars().count() > 48 {
            bail!("Model names must contain 1–48 characters.");
        }
        if version.is_empty() || version.chars().count() > 24 {
            bail!("Model versions must contain 1–24 characters.");
        }
        if self.models.iter().any(|model| {
            model.draft.name.eq_ignore_ascii_case(&name)
                && model.draft.version.eq_ignore_ascii_case(&version)
        }) {
            bail!("That model name and version already exist.");
        }
        if !draft.parameters_b.is_finite()
            || !(1.0..=max_parameters_b).contains(&draft.parameters_b)
        {
            bail!(
                "Model parameters must be between 1B and {:.0}T.",
                max_parameters_b / 1_000.0
            );
        }
        if !draft.allocation.is_finite() || !(0.01..=1.0).contains(&draft.allocation) {
            bail!("Compute allocation must be between 1% and 100%.");
        }
        if self.active_model_id.is_some() && self.queue.len() >= MAX_QUEUED_JOBS {
            bail!("The training queue already contains five jobs.");
        }
        if draft.dataset == DatasetQuality::SyntheticSelfPlay && self.trained_count() == 0 {
            bail!("Train or deploy a model before generating synthetic self-play data.");
        }
        if let Some(parent_id) = draft.parent_id {
            let parent = self
                .model(parent_id)
                .ok_or_else(|| anyhow::anyhow!("The selected parent model no longer exists."))?;
            if parent.status != ModelStatus::Ready || parent.archived {
                bail!("Only a ready model can be used as a parent.");
            }
        }
        draft.name = name;
        draft.version = version;
        let cost = training_cost(&draft);
        if *credits < cost {
            bail!("Creating this training run costs ${cost:.0}.");
        }
        *credits -= cost;

        let id = self.next_model_id.max(1);
        self.next_model_id = id.saturating_add(1);
        let required_seconds = training_duration(&draft);
        let record = ModelRecord {
            id,
            hallucination_rate: draft.dataset.hallucination_baseline(),
            required_seconds,
            draft,
            ..ModelRecord::default()
        };
        self.models.push(record);
        if self.active_model_id.is_none() {
            self.active_model_id = Some(id);
            self.model_mut(id).expect("model was inserted").status = ModelStatus::Training;
        } else {
            self.queue.push(id);
        }
        Ok(id)
    }

    pub fn create_fine_tune(
        &mut self,
        model_id: u64,
        specialization: FineTuneSpecialization,
        credits: &mut f64,
    ) -> Result<u64> {
        let parent = self
            .model(model_id)
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .ok_or_else(|| anyhow::anyhow!("Select a ready model to fine-tune."))?;
        let mut draft = parent.draft.clone();
        draft.name = format!("{} {}", parent.draft.name, specialization.name());
        draft.version = "v1.0-ft".to_owned();
        draft.parameters_b = (parent.draft.parameters_b * 0.1).max(1.0);
        draft.parent_id = Some(model_id);
        draft.specialization = Some(specialization);
        draft.dataset = DatasetQuality::LicensedEnterprise;
        self.create_model(draft, credits)
    }

    pub fn create_distillation(&mut self, model_id: u64, credits: &mut f64) -> Result<u64> {
        let parent = self
            .model(model_id)
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .ok_or_else(|| anyhow::anyhow!("Select a ready model to distill."))?;
        let mut draft = parent.draft.clone();
        draft.name = format!("{} Edge", parent.draft.name);
        draft.version = "v1.0-distilled".to_owned();
        draft.parameters_b = (parent.draft.parameters_b * 0.05).max(1.0);
        draft.parent_id = Some(model_id);
        draft.specialization = None;
        draft.distilled = true;
        draft.dataset = DatasetQuality::SyntheticSelfPlay;
        self.create_model(draft, credits)
    }

    pub fn set_hosting(&mut self, model_id: u64, hosted: bool) -> Result<()> {
        let model = self.ready_model_mut(model_id)?;
        if hosted && model.open_source {
            bail!("Open-source models do not earn direct API revenue.");
        }
        model.hosted = hosted;
        Ok(())
    }

    pub fn set_open_source(&mut self, model_id: u64, open_source: bool) -> Result<bool> {
        let model = self.ready_model_mut(model_id)?;
        model.open_source = open_source;
        if open_source {
            model.hosted = false;
            if !model.open_source_rewarded {
                model.open_source_rewarded = true;
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn evaluate_safety(&mut self, model_id: u64, credits: &mut f64) -> Result<()> {
        let model = self.ready_model_mut(model_id)?;
        let cost = 500.0 + model.draft.parameters_b.log2().max(0.0) as f64 * 45.0;
        if *credits < cost {
            bail!("Safety evaluation costs ${cost:.0}.");
        }
        *credits -= cost;
        model.safety_checked = true;
        model.hallucination_rate = (model.hallucination_rate * 0.55).max(0.015);
        model.elo = model.elo.saturating_add(25);
        model.benchmarks.reasoning = model.benchmarks.reasoning.saturating_add(20);
        Ok(())
    }

    pub fn set_quantization(
        &mut self,
        model_id: u64,
        quantization: ModelQuantization,
    ) -> Result<()> {
        let model = self.ready_model_mut(model_id)?;
        model.quantization = quantization;
        model.hallucination_rate = (model.draft.dataset.hallucination_baseline()
            + quantization.hallucination_penalty())
        .clamp(0.01, 0.95);
        model.benchmarks = BenchmarkScores::evaluate(&model.draft, quantization, model.rlhf_points);
        model.elo = model.benchmarks.average();
        Ok(())
    }

    pub fn set_price(&mut self, model_id: u64, price: f32) -> Result<()> {
        if !price.is_finite() || !(0.1..=500.0).contains(&price) {
            bail!("API price must be between $0.10 and $500 per million tokens.");
        }
        self.ready_model_mut(model_id)?.price_per_million = price;
        Ok(())
    }

    pub fn upgrade_context(&mut self, model_id: u64, credits: &mut f64) -> Result<u32> {
        let model = self.ready_model_mut(model_id)?;
        let (new_window, cost) = match model.context_window_tokens {
            0..=4_096 => (131_072, 2_000.0),
            4_097..=131_072 => (10_000_000, 15_000.0),
            _ => bail!("This model already supports the maximum 10M-token context."),
        };
        if *credits < cost {
            bail!("Context upgrade costs ${cost:.0}.");
        }
        *credits -= cost;
        model.context_window_tokens = new_window;
        Ok(new_window)
    }

    pub fn run_rlhf(&mut self, model_id: u64, credits: &mut f64) -> Result<()> {
        const COST: f64 = 2_500.0;
        if *credits < COST {
            bail!("Human-feedback annotation costs ${COST:.0}.");
        }
        let model = self.ready_model_mut(model_id)?;
        *credits -= COST;
        model.rlhf_points = model.rlhf_points.saturating_add(100);
        model.hallucination_rate = (model.hallucination_rate * 0.68).max(0.01);
        model.customer_retention = (model.customer_retention + 0.12).min(1.0);
        model.benchmarks =
            BenchmarkScores::evaluate(&model.draft, model.quantization, model.rlhf_points);
        model.benchmarks.reasoning = model.benchmarks.reasoning.saturating_add(100);
        model.elo = model.benchmarks.average();
        Ok(())
    }

    pub fn archive(&mut self, model_id: u64) -> Result<()> {
        if self.active_model_id == Some(model_id) || self.queue.contains(&model_id) {
            bail!("Remove the model from active training before archiving it.");
        }
        let model = self.ready_model_mut(model_id)?;
        model.hosted = false;
        model.archived = true;
        model.status = ModelStatus::Archived;
        Ok(())
    }

    pub fn rollback(&mut self, model_id: u64) -> Result<()> {
        if self.active_model_id != Some(model_id) {
            bail!("Only the active diverged run can be rolled back.");
        }
        let model = self.model_mut(model_id).expect("active model exists");
        if model.status != ModelStatus::Diverged {
            bail!("This training run has not diverged.");
        }
        model.progress_seconds = model.checkpoint_progress;
        model.status = ModelStatus::Training;
        model
            .loss_curve
            .push(model.loss_curve.last().copied().unwrap_or(1.0) * 1.2);
        trim_loss_curve(model);
        Ok(())
    }

    pub fn tune_learning_rate(&mut self, model_id: u64) -> Result<f32> {
        if self.active_model_id != Some(model_id) {
            bail!("Only the active training run can be tuned.");
        }
        let model = self.model_mut(model_id).expect("active model exists");
        if model.status != ModelStatus::Diverged {
            bail!("Learning-rate tuning is only available after divergence.");
        }
        model.learning_rate = (model.learning_rate * 0.5).max(0.00001);
        model.status = ModelStatus::Training;
        Ok(model.learning_rate)
    }

    pub fn api_revenue_per_second(&self, available_tokens_per_second: f64) -> f64 {
        if !available_tokens_per_second.is_finite() || available_tokens_per_second <= 0.0 {
            return 0.0;
        }
        let hosted = self
            .models
            .iter()
            .filter(|model| {
                model.hosted
                    && !model.open_source
                    && !model.archived
                    && model.status == ModelStatus::Ready
            })
            .collect::<Vec<_>>();
        if hosted.is_empty() {
            return 0.0;
        }
        let tokens_per_model = available_tokens_per_second * 0.55 / hosted.len() as f64;
        hosted
            .into_iter()
            .map(|model| {
                let price = f64::from(model.price_per_million);
                let price_demand = (1.8 - price / 100.0).clamp(0.2, 1.8);
                let context_bonus =
                    1.0 + f64::from(model.context_window_tokens.max(4_096).ilog2() - 12) * 0.025;
                let quality = f64::from(1.0 - model.hallucination_rate * 0.65)
                    * f64::from(model.customer_retention);
                let served_tokens = tokens_per_model
                    * model.quantization.throughput_multiplier()
                    * price_demand
                    * context_bonus
                    * quality
                    * f64::from(model.draft.power_multiplier())
                    * model.draft.demand_multiplier();
                served_tokens / 1_000_000.0 * price
            })
            .sum()
    }

    pub fn tick(
        &mut self,
        delta_seconds: f32,
        compute_tflops: f32,
        community_talent: f32,
        research_speed: f32,
        data_scrubbing: bool,
    ) -> Vec<ModelEvent> {
        if !delta_seconds.is_finite() || delta_seconds <= 0.0 {
            return Vec::new();
        }
        let active_id = self.active_model_id;
        let mut random = self.rng_state;
        let mut events = Vec::new();
        let mut completed = None;
        let mut breakthrough = false;
        for model in &mut self.models {
            if Some(model.id) == active_id && model.status == ModelStatus::Training {
                let compute_factor = (compute_tflops / BASE_TFLOPS_PER_RACK).max(0.0).sqrt();
                if compute_factor > 0.0 {
                    model.elapsed_seconds += delta_seconds;
                    model.progress_seconds += delta_seconds
                        * model.draft.allocation.clamp(0.0, 1.0)
                        * compute_factor
                        * (1.0 + community_talent.clamp(0.0, 0.5))
                        * research_speed.max(1.0);
                    model.checkpoint_timer += delta_seconds;
                    model.loss_timer += delta_seconds;
                    model.divergence_timer += delta_seconds;

                    while model.loss_timer >= 1.0 {
                        model.loss_timer -= 1.0;
                        let noise = (random_unit(&mut random) - 0.5) * 0.012;
                        let quality = (model.draft.dataset.quality()
                            + if data_scrubbing { 0.08 } else { 0.0 })
                        .min(1.0);
                        let decay = (model.learning_rate * quality * 7.0).clamp(0.0001, 0.25);
                        let previous = model.loss_curve.last().copied().unwrap_or(4.0);
                        model
                            .loss_curve
                            .push((previous * (1.0 - decay) + noise).max(0.01));
                        trim_loss_curve(model);
                    }

                    while model.checkpoint_timer >= 30.0 {
                        model.checkpoint_timer -= 30.0;
                        model.checkpoint_progress = model.progress_seconds;
                        model.checkpoint_count = model.checkpoint_count.saturating_add(1);
                        events.push(ModelEvent::Checkpoint);
                    }

                    while model.divergence_timer >= 10.0 && model.status == ModelStatus::Training {
                        model.divergence_timer -= 10.0;
                        let size_risk = ((model.draft.parameters_b / 100_000.0) * 0.12) as f32;
                        let data_risk = if !data_scrubbing
                            && model.draft.dataset == DatasetQuality::WebScrape
                        {
                            0.02
                        } else {
                            0.0
                        };
                        let risk = (0.008 + model.learning_rate * 0.12 + size_risk + data_risk)
                            .clamp(0.0, 0.35);
                        if random_unit(&mut random) < risk {
                            model.status = ModelStatus::Diverged;
                            model.divergence_count = model.divergence_count.saturating_add(1);
                            if let Some(loss) = model.loss_curve.last_mut() {
                                *loss = (*loss * 1.8).min(8.0);
                            }
                            events.push(ModelEvent::Diverged(model.id));
                            break;
                        }
                        if model.draft.parameters_b >= 100.0
                            && !model.breakthrough_awarded
                            && random_unit(&mut random) < 0.001
                        {
                            model.breakthrough_awarded = true;
                            breakthrough = true;
                            events.push(ModelEvent::Breakthrough(model.id));
                        }
                    }
                    if model.status == ModelStatus::Training
                        && model.progress_seconds >= model.required_seconds
                    {
                        model.progress_seconds = model.required_seconds;
                        model.status = ModelStatus::Ready;
                        model.benchmarks = BenchmarkScores::evaluate(
                            &model.draft,
                            model.quantization,
                            model.rlhf_points,
                        );
                        model.elo = model.benchmarks.average();
                        model.hallucination_rate = (model.draft.dataset.hallucination_baseline()
                            + model.quantization.hallucination_penalty())
                        .clamp(0.01, 0.95);
                        completed = Some(model.id);
                        events.push(ModelEvent::Completed(model.id));
                    }
                }
            }

            if model.hosted
                && !model.safety_checked
                && !model.archived
                && model.status == ModelStatus::Ready
            {
                model.pr_check_timer += delta_seconds;
                if model.pr_check_timer >= 30.0 {
                    model.pr_check_timer -= 30.0;
                    let risk = (0.004 + model.hallucination_rate * 0.035).clamp(0.0, 0.05);
                    if random_unit(&mut random) < risk {
                        let fine = 5_000.0 + f64::from(model.elo) * 2.0;
                        model.hosted = false;
                        model.customer_retention = (model.customer_retention - 0.25).max(0.1);
                        events.push(ModelEvent::PrDisaster(model.id, fine));
                    }
                }
            }
        }
        self.rng_state = random;
        if breakthrough {
            self.permanent_tps_bonus += 0.15;
        }
        if completed.is_some() {
            self.active_model_id = None;
            self.start_next_queued();
        }
        events
    }

    pub fn validate(&self) -> Result<()> {
        if self.models.len() > MAX_MODELS
            || self.queue.len() > MAX_QUEUED_JOBS
            || !self.permanent_tps_bonus.is_finite()
            || self.permanent_tps_bonus < 0.0
            || !self.community_talent.is_finite()
            || !(0.0..=0.5).contains(&self.community_talent)
        {
            bail!("Save contains invalid model-lab progression.");
        }
        let mut ids = Vec::with_capacity(self.models.len());
        for model in &self.models {
            if model.id == 0
                || ids.contains(&model.id)
                || model.draft.name.trim().is_empty()
                || model.draft.name.chars().count() > 48
                || model.draft.version.trim().is_empty()
                || model.draft.version.chars().count() > 24
                || !model.draft.parameters_b.is_finite()
                || !(1.0..=1_000_000.0).contains(&model.draft.parameters_b)
                || model.draft.capabilities.is_empty()
                || !model.draft.allocation.is_finite()
                || !(0.01..=1.0).contains(&model.draft.allocation)
                || !model.progress_seconds.is_finite()
                || !model.required_seconds.is_finite()
                || model.required_seconds <= 0.0
                || !model.checkpoint_progress.is_finite()
                || !model.learning_rate.is_finite()
                || !(0.00001..=1.0).contains(&model.learning_rate)
                || !model.hallucination_rate.is_finite()
                || !(0.0..=1.0).contains(&model.hallucination_rate)
                || !model.customer_retention.is_finite()
                || !(0.0..=1.0).contains(&model.customer_retention)
                || !model.price_per_million.is_finite()
                || !(0.1..=500.0).contains(&model.price_per_million)
                || model.loss_curve.len() > MAX_LOSS_SAMPLES
                || model.loss_curve.iter().any(|loss| !loss.is_finite())
            {
                bail!("Save contains invalid data for model {}.", model.id);
            }
            ids.push(model.id);
        }
        for id in &self.queue {
            if !ids.contains(id)
                || self
                    .model(*id)
                    .is_none_or(|model| model.status != ModelStatus::Queued)
            {
                bail!("Save contains an invalid training-queue entry.");
            }
        }
        if let Some(id) = self.active_model_id {
            if self.model(id).is_none_or(|model| {
                !matches!(model.status, ModelStatus::Training | ModelStatus::Diverged)
            }) {
                bail!("Save contains an invalid active training model.");
            }
        }
        Ok(())
    }

    fn ready_model_mut(&mut self, model_id: u64) -> Result<&mut ModelRecord> {
        self.model_mut(model_id)
            .filter(|model| model.status == ModelStatus::Ready && !model.archived)
            .ok_or_else(|| anyhow::anyhow!("Select a ready, non-archived model."))
    }

    fn model_mut(&mut self, id: u64) -> Option<&mut ModelRecord> {
        self.models.iter_mut().find(|model| model.id == id)
    }

    fn start_next_queued(&mut self) {
        while let Some(id) = self.queue.first().copied() {
            self.queue.remove(0);
            let Some(model) = self.model_mut(id) else {
                continue;
            };
            model.status = ModelStatus::Training;
            self.active_model_id = Some(id);
            break;
        }
    }
}

fn training_cost(draft: &ModelDraft) -> f64 {
    let baseline = 200.0 + draft.parameters_b.sqrt() * 150.0 * draft.dataset.cost_multiplier();
    let extra_capabilities = draft.capabilities.len().saturating_sub(1) as f64;
    let capability_multiplier =
        1.0 + 0.45 * extra_capabilities + 0.10 * extra_capabilities.powf(1.5);
    baseline * capability_multiplier
}

fn training_duration(draft: &ModelDraft) -> f32 {
    let specialization = if draft.specialization.is_some() {
        0.55
    } else if draft.distilled {
        0.45
    } else {
        1.0
    };
    let baseline = 30.0
        * draft.parameters_b.sqrt()
        * f64::from(draft.architecture.training_multiplier())
        * f64::from(draft.dataset.training_multiplier())
        * specialization;
    let extra_capabilities = draft.capabilities.len().saturating_sub(1) as f64;
    let capability_multiplier =
        1.0 + 0.35 * extra_capabilities + 0.08 * extra_capabilities.powf(1.4);
    (baseline * capability_multiplier) as f32
}

fn quantization_speed_score(quantization: ModelQuantization) -> u16 {
    match quantization {
        ModelQuantization::Fp16 => 0,
        ModelQuantization::Fp8 => 40,
        ModelQuantization::Int4 => 90,
        ModelQuantization::Ternary => 150,
    }
}

fn trim_loss_curve(model: &mut ModelRecord) {
    if model.loss_curve.len() > MAX_LOSS_SAMPLES {
        let overflow = model.loss_curve.len() - MAX_LOSS_SAMPLES;
        model.loss_curve.drain(..overflow);
    }
}

fn random_unit(state: &mut u64) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    ((*state >> 40) as u32 as f32) / ((1_u32 << 24) as f32)
}

impl Simulation {
    pub fn create_custom_model(&mut self, draft: ModelDraft) -> Result<u64> {
        if self.active_training.is_some() {
            bail!("Finish legacy model training before starting a Frontier Lab run.");
        }
        if draft.architecture == ModelArchitecture::MixtureOfExperts
            && !self.tech_is_unlocked(TechKind::SparseActivation)
        {
            bail!("Research Sparse Activation before training Mixture-of-Experts models.");
        }
        let max_parameters_b = if self.tech_is_unlocked(TechKind::QuantumErrorCorrection) {
            1_000_000.0
        } else {
            100_000.0
        };
        self.model_lab
            .create_model_up_to(draft, &mut self.credits, max_parameters_b)
    }

    pub fn model_vram_usage_gb(&self, parameters_b: f64) -> f64 {
        let flash_attention = if self.tech_is_unlocked(TechKind::FlashAttention) {
            0.75
        } else {
            1.0
        };
        parameters_b.max(0.0) * 2.0 * flash_attention
    }

    pub fn create_fine_tune(
        &mut self,
        model_id: u64,
        specialization: FineTuneSpecialization,
    ) -> Result<u64> {
        if self.active_training.is_some() {
            bail!("Finish legacy model training before starting a Frontier Lab run.");
        }
        self.model_lab
            .create_fine_tune(model_id, specialization, &mut self.credits)
    }

    pub fn create_distillation(&mut self, model_id: u64) -> Result<u64> {
        if self.active_training.is_some() {
            bail!("Finish legacy model training before starting a Frontier Lab run.");
        }
        self.model_lab
            .create_distillation(model_id, &mut self.credits)
    }

    pub fn model_hosting(&mut self, model_id: u64, hosted: bool) -> Result<()> {
        self.model_lab.set_hosting(model_id, hosted)
    }

    pub fn set_model_open_source(&mut self, model_id: u64, open_source: bool) -> Result<()> {
        if self.model_lab.set_open_source(model_id, open_source)? {
            self.reputation = self.reputation.saturating_add(100);
            self.model_lab.community_talent = (self.model_lab.community_talent + 0.05).min(0.5);
        }
        Ok(())
    }

    pub fn evaluate_model_safety(&mut self, model_id: u64) -> Result<()> {
        self.model_lab.evaluate_safety(model_id, &mut self.credits)
    }

    pub fn set_model_quantization(
        &mut self,
        model_id: u64,
        quantization: ModelQuantization,
    ) -> Result<()> {
        self.model_lab.set_quantization(model_id, quantization)
    }

    pub fn set_model_price(&mut self, model_id: u64, price: f32) -> Result<()> {
        self.model_lab.set_price(model_id, price)
    }

    pub fn upgrade_model_context(&mut self, model_id: u64) -> Result<u32> {
        self.model_lab.upgrade_context(model_id, &mut self.credits)
    }

    pub fn run_model_rlhf(&mut self, model_id: u64) -> Result<()> {
        self.model_lab.run_rlhf(model_id, &mut self.credits)
    }

    pub fn archive_model(&mut self, model_id: u64) -> Result<()> {
        self.model_lab.archive(model_id)
    }

    pub fn rollback_model(&mut self, model_id: u64) -> Result<()> {
        self.model_lab.rollback(model_id)
    }

    pub fn tune_model_learning_rate(&mut self, model_id: u64) -> Result<f32> {
        self.model_lab.tune_learning_rate(model_id)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DatasetQuality, FineTuneSpecialization, ModelArchitecture, ModelCapability, ModelDraft,
        ModelLab, ModelQuantization, ModelRecord, ModelStatus,
    };
    use crate::sim::{Simulation, TechKind};

    fn cheap_draft(name: &str) -> ModelDraft {
        ModelDraft {
            name: name.to_owned(),
            version: "v1.0".to_owned(),
            parameters_b: 1.0,
            allocation: 1.0,
            dataset: DatasetQuality::CuratedAcademic,
            ..ModelDraft::default()
        }
    }

    fn finish_active(simulation: &mut Simulation) {
        for _ in 0..30_000 {
            if simulation.model_lab.active_model_id.is_none() {
                break;
            }
            if let Some(model) = simulation
                .model_lab
                .active()
                .filter(|model| model.status == ModelStatus::Diverged)
            {
                let id = model.id;
                simulation
                    .rollback_model(id)
                    .expect("diverged run rolls back to checkpoint");
                continue;
            }
            simulation.tick(1.0 / 60.0);
        }
    }

    #[test]
    fn custom_models_train_checkpoint_and_save_benchmarks() {
        let mut simulation = Simulation::new();
        simulation.credits = 10_000.0;
        let model_id = simulation
            .create_custom_model(cheap_draft("Atlas"))
            .expect("custom model enters the lab");
        finish_active(&mut simulation);
        let model = simulation
            .model_lab
            .model(model_id)
            .expect("model persists");

        assert_eq!(model.status, ModelStatus::Ready);
        assert!(model.checkpoint_count > 0);
        let minimum_loss = model
            .loss_curve
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min);
        assert!(minimum_loss < model.loss_curve[0]);
        assert!(model.elo > 0);
        assert!(model.benchmarks.reasoning > 0);
    }

    #[test]
    fn capability_scaling_preserves_single_capability_baseline_and_increases_cost_and_time() {
        let single = cheap_draft("Single");
        let mut dual = single.clone();
        dual.capabilities = vec![ModelCapability::Text, ModelCapability::Vision];
        let mut triple = dual.clone();
        triple.capabilities.push(ModelCapability::Audio);
        let legacy_baseline_cost =
            200.0 + single.parameters_b.sqrt() * 150.0 * single.dataset.cost_multiplier();
        let legacy_baseline_time = 30.0
            * single.parameters_b.sqrt()
            * f64::from(single.architecture.training_multiplier())
            * f64::from(single.dataset.training_multiplier());

        assert_eq!(single.estimated_training_cost(), legacy_baseline_cost);
        assert_eq!(
            single.estimated_training_duration(),
            legacy_baseline_time as f32
        );
        assert!(single.estimated_training_cost() < dual.estimated_training_cost());
        assert!(dual.estimated_training_cost() < triple.estimated_training_cost());
        assert!(single.estimated_training_duration() < dual.estimated_training_duration());
        assert!(dual.estimated_training_duration() < triple.estimated_training_duration());

        let dual_full_allocation_time = dual.estimated_training_duration();
        dual.allocation = 0.5;
        assert!(
            (dual.estimated_training_duration() * 0.5 - dual_full_allocation_time).abs() < 0.001
        );
    }

    #[test]
    fn capability_synergies_activate_only_for_their_required_combinations() {
        let cases = [
            (
                vec![ModelCapability::Code, ModelCapability::Reasoning],
                "Agentic Architect",
            ),
            (
                vec![ModelCapability::Vision, ModelCapability::Robotics],
                "Embodied AI",
            ),
            (
                vec![
                    ModelCapability::Text,
                    ModelCapability::Vision,
                    ModelCapability::Audio,
                ],
                "Omni-Modal",
            ),
            (
                vec![ModelCapability::Reasoning, ModelCapability::Scientific],
                "Discovery Engine",
            ),
        ];
        for (capabilities, expected) in cases {
            let draft = ModelDraft {
                capabilities,
                ..ModelDraft::default()
            };
            assert_eq!(draft.synergy_summary(), expected);
            assert!(draft.power_score() > 100);
        }
        assert_eq!(
            ModelDraft {
                capabilities: vec![ModelCapability::Text, ModelCapability::Vision],
                ..ModelDraft::default()
            }
            .capability_badge(),
            Some("MULTIMODAL")
        );
        assert_eq!(
            ModelDraft {
                capabilities: ModelCapability::ALL.to_vec(),
                ..ModelDraft::default()
            }
            .capability_badge(),
            Some("FRONTIER OMNI")
        );
    }

    #[test]
    fn multi_capability_models_raise_tps_revenue_value_and_contract_compute() {
        let single = ModelDraft {
            capabilities: vec![ModelCapability::Code],
            ..ModelDraft::default()
        };
        let multi = ModelDraft {
            capabilities: vec![ModelCapability::Code, ModelCapability::Reasoning],
            ..ModelDraft::default()
        };
        let mut single_lab = ModelLab::default();
        single_lab.models.push(ModelRecord {
            id: 1,
            draft: single,
            status: ModelStatus::Ready,
            elo: 600,
            hosted: true,
            ..ModelRecord::default()
        });
        let mut multi_lab = ModelLab::default();
        multi_lab.models.push(ModelRecord {
            id: 1,
            draft: multi,
            status: ModelStatus::Ready,
            elo: 600,
            hosted: true,
            ..ModelRecord::default()
        });

        assert_eq!(single_lab.tps_contribution_multiplier(), 1.0);
        assert!(multi_lab.tps_contribution_multiplier() > 1.0);
        assert!(multi_lab.contract_compute_multiplier() > 1.0);
        assert!(multi_lab.capability_valuation_contribution() > 0.0);
        assert!(
            multi_lab.api_revenue_per_second(50_000.0)
                > single_lab.api_revenue_per_second(50_000.0)
        );
        assert!(
            ModelLab {
                models: vec![ModelRecord {
                    draft: ModelDraft {
                        capabilities: vec![
                            ModelCapability::Reasoning,
                            ModelCapability::Scientific,
                        ],
                        ..ModelDraft::default()
                    },
                    status: ModelStatus::Ready,
                    ..ModelRecord::default()
                }],
                ..ModelLab::default()
            }
            .research_speed_multiplier()
                > 1.0
        );
        assert!(
            ModelLab {
                models: vec![ModelRecord {
                    draft: ModelDraft {
                        capabilities: vec![ModelCapability::Vision, ModelCapability::Robotics],
                        ..ModelDraft::default()
                    },
                    status: ModelStatus::Ready,
                    ..ModelRecord::default()
                }],
                ..ModelLab::default()
            }
            .hardware_value_multiplier()
                > 1.0
        );
    }

    #[test]
    fn model_save_round_trip_preserves_capabilities_and_migrates_legacy_archetypes() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation
            .create_custom_model(ModelDraft {
                name: "Cross-modal".to_owned(),
                capabilities: vec![ModelCapability::Code, ModelCapability::Reasoning],
                ..ModelDraft::default()
            })
            .expect("cross-modal model created");
        let json = simulation
            .export_save_json()
            .expect("model save serializes");
        let decoded = Simulation::import_save_json(&json).expect("model save loads");
        let draft = &decoded.model_lab.models[0].draft;
        assert_eq!(
            draft.capabilities,
            vec![ModelCapability::Code, ModelCapability::Reasoning]
        );
        assert_eq!(draft.synergy_summary(), "Agentic Architect");

        let mut legacy: serde_json::Value = serde_json::from_str(&json).expect("save JSON parses");
        {
            let legacy_draft = legacy["simulation"]["model_lab"]["models"][0]["draft"]
                .as_object_mut()
                .expect("model draft is an object");
            legacy_draft.remove("capabilities");
            legacy_draft.insert(
                "archetype".to_owned(),
                serde_json::Value::String("multimodal".to_owned()),
            );
        }
        let migrated = Simulation::import_save_json(&legacy.to_string())
            .expect("legacy modality save migrates");
        assert_eq!(
            migrated.model_lab.models[0].draft.capabilities,
            vec![
                ModelCapability::Text,
                ModelCapability::Vision,
                ModelCapability::Audio
            ]
        );

        legacy["simulation"]["model_lab"]["models"][0]["draft"]["archetype"] =
            serde_json::Value::String("reasoning".to_owned());
        let migrated_single = Simulation::import_save_json(&legacy.to_string())
            .expect("legacy single modality save migrates");
        assert_eq!(
            migrated_single.model_lab.models[0].draft.capabilities,
            vec![ModelCapability::Reasoning]
        );
    }

    #[test]
    fn training_queue_is_bounded_and_starts_next_job() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        let first = simulation
            .create_custom_model(cheap_draft("First"))
            .expect("first job starts");
        let second = simulation
            .create_custom_model(cheap_draft("Second"))
            .expect("second job is queued");
        assert_eq!(simulation.model_lab.active_model_id, Some(first));
        assert_eq!(simulation.model_lab.queue, vec![second]);
        finish_active(&mut simulation);
        assert_eq!(
            simulation.model_lab.model(first).map(|model| model.status),
            Some(ModelStatus::Ready)
        );
        assert_eq!(
            simulation.model_lab.model(second).map(|model| model.status),
            Some(ModelStatus::Ready)
        );
    }

    #[test]
    fn training_registry_supports_specializations_and_lineage() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        let base = simulation
            .create_custom_model(cheap_draft("Parent"))
            .expect("base model created");
        finish_active(&mut simulation);
        let specialized = simulation
            .create_fine_tune(base, FineTuneSpecialization::Healthcare)
            .expect("fine tune created");
        assert_eq!(
            simulation
                .model_lab
                .model(specialized)
                .and_then(|model| model.draft.parent_id),
            Some(base)
        );
        finish_active(&mut simulation);
        let distilled = simulation
            .create_distillation(specialized)
            .expect("trained fine tune can be distilled");
        assert_eq!(
            simulation
                .model_lab
                .model(distilled)
                .map(|model| model.draft.distilled),
            Some(true)
        );
    }

    #[test]
    fn model_deployment_quantization_context_safety_and_api_economics_work() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation.unlocked_tech.push(TechKind::SparseActivation);
        let model_id = simulation
            .create_custom_model(ModelDraft {
                capabilities: vec![ModelCapability::Reasoning],
                architecture: ModelArchitecture::MixtureOfExperts,
                ..cheap_draft("Hosted")
            })
            .expect("custom model created");
        finish_active(&mut simulation);
        simulation
            .set_model_quantization(model_id, ModelQuantization::Int4)
            .expect("quantization is configurable");
        simulation
            .upgrade_model_context(model_id)
            .expect("context can be upgraded");
        simulation
            .evaluate_model_safety(model_id)
            .expect("safety evaluation completes");
        simulation
            .model_hosting(model_id, true)
            .expect("ready model can be hosted");
        let revenue = simulation.model_lab.api_revenue_per_second(50_000.0);
        assert!(revenue > 0.0);
        assert!(simulation.model_lab.model(model_id).unwrap().safety_checked);
    }

    #[test]
    fn frontier_architectures_and_100t_plus_models_require_their_tech() {
        let mut simulation = Simulation::new();
        simulation.credits = 1_000_000.0;
        let moe = ModelDraft {
            architecture: ModelArchitecture::MixtureOfExperts,
            ..cheap_draft("Sparse")
        };
        assert!(simulation.create_custom_model(moe).is_err());

        simulation.unlocked_tech.push(TechKind::SparseActivation);
        let large = ModelDraft {
            architecture: ModelArchitecture::MixtureOfExperts,
            parameters_b: 100_001.0,
            ..cheap_draft("Quantum")
        };
        assert!(simulation.create_custom_model(large.clone()).is_err());

        simulation
            .unlocked_tech
            .push(TechKind::QuantumErrorCorrection);
        assert!(simulation.create_custom_model(large).is_ok());
    }
}
