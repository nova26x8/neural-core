use std::{fs, path::PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::geo::is_land;

pub mod economy_events;
mod models;
pub mod section8;
pub use economy_events::{
    current_unix_day, current_unix_seconds, spot_price_multiplier, AchievementId, AnalyticsHistory,
    AnalyticsSample, BalancePack, BoostKind, BoostState, LoanState, MacroCycle, OfflineSummary,
    PrestigePerkKind, PrestigePerks, ProfitBreakdown, StreakState, DAY_CYCLE_SECONDS,
};
pub use models::{
    DatasetQuality, FineTuneSpecialization, ModelArchitecture, ModelCapability, ModelDraft,
    ModelEvent, ModelLab, ModelQuantization, ModelRecord, ModelStatus,
};
pub use section8::{
    AgiCrisisState, BoardReport, HubBlueprint, OrbitalDataCenter, PlayerBranding, ScenarioKind,
    ScenarioState, UnderseaDataCenter,
};

const SAVE_VERSION: u32 = 1;
const BASE_TFLOPS_PER_RACK: f32 = 48.0;
const RACK_POWER_KW: f32 = 42.0;
const RACK_HEAT_KW: f32 = 38.0;
const COOLING_CAPACITY_KW: f32 = 50.0;
const PRESTIGE_THRESHOLD: f64 = 1_000_000.0;
pub const MAX_DATA_CENTERS_PER_CORP: usize = 10;
pub const MIN_HUB_SEPARATION_KM: f64 = 500.0;
pub const DATA_CENTER_BUILD_COST: f64 = 500.0;

fn event_seed() -> u64 {
    0x7A31_52D9_4C08_E6B5
}

fn random_unit(state: &mut u64) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    ((*state >> 40) as u32 as f32) / ((1_u32 << 24) as f32)
}

pub fn has_enough_spacing(latitude: f64, longitude: f64, existing_hubs: &[(f64, f64)]) -> bool {
    if !latitude.is_finite()
        || !longitude.is_finite()
        || !(-90.0..=90.0).contains(&latitude)
        || !(-180.0..=180.0).contains(&longitude)
    {
        return false;
    }
    existing_hubs
        .iter()
        .all(|(other_latitude, other_longitude)| {
            great_circle_distance_km_f64(latitude, longitude, *other_latitude, *other_longitude)
                >= MIN_HUB_SEPARATION_KM
        })
}

fn great_circle_distance_km_f64(lat_a: f64, lon_a: f64, lat_b: f64, lon_b: f64) -> f64 {
    let lat_a = lat_a.to_radians();
    let lat_b = lat_b.to_radians();
    let delta_lat = lat_b - lat_a;
    let delta_lon = (lon_b - lon_a).to_radians();
    let haversine = (delta_lat * 0.5).sin().powi(2)
        + lat_a.cos() * lat_b.cos() * (delta_lon * 0.5).sin().powi(2);
    6_371.0 * 2.0 * haversine.sqrt().atan2((1.0 - haversine).max(0.0).sqrt())
}

fn sample_land_site(rng: &mut u64, existing_hubs: &[(f64, f64)]) -> Option<(f64, f64)> {
    for _ in 0..512 {
        let sine_latitude = f64::from(random_unit(rng) * 1.8 - 0.9);
        let latitude = sine_latitude.asin().to_degrees();
        let longitude = f64::from(random_unit(rng) * 360.0 - 180.0);
        if is_land(latitude, longitude) && has_enough_spacing(latitude, longitude, existing_hubs) {
            return Some((latitude, longitude));
        }
    }
    None
}

fn nearest_region(latitude: f64, longitude: f64) -> RegionId {
    RegionId::ALL
        .into_iter()
        .min_by(|left, right| {
            let left = left.spec();
            let right = right.spec();
            let left_distance = great_circle_distance_km_f64(
                latitude,
                longitude,
                f64::from(left.latitude),
                f64::from(left.longitude),
            );
            let right_distance = great_circle_distance_km_f64(
                latitude,
                longitude,
                f64::from(right.latitude),
                f64::from(right.longitude),
            );
            left_distance.total_cmp(&right_distance)
        })
        .unwrap_or(RegionId::TokyoHq)
}

fn rack_compute_multiplier(tier: u8) -> f32 {
    match tier.clamp(1, 10) {
        1 => 1.0,
        2 => 1.25,
        3 => 1.6,
        4 => 2.0,
        5 => 2.6,
        6 => 3.3,
        7 => 4.2,
        8 => 5.3,
        9 => 6.7,
        _ => 8.4,
    }
}

fn rack_power_multiplier(tier: u8) -> f32 {
    1.0 + tier.saturating_sub(1).min(9) as f32 * 0.055
}

fn rack_heat_multiplier(tier: u8) -> f32 {
    1.0 + tier.saturating_sub(1).min(9) as f32 * 0.075
}

fn rack_tier_sum(node: &FacilityNode, multiplier: fn(u8) -> f32) -> f32 {
    if node.rack_tiers.is_empty() {
        node.racks as f32 * multiplier(node.rack_tier)
    } else {
        node.rack_tiers
            .iter()
            .map(|tier| multiplier(*tier))
            .sum::<f32>()
            + node.racks.saturating_sub(node.rack_tiers.len() as u32) as f32
                * multiplier(node.rack_tier)
    }
}

fn rack_power_kw(node: &FacilityNode) -> f32 {
    RACK_POWER_KW
        * rack_tier_sum(node, rack_power_multiplier)
        * node.overclock.compute_multiplier().powf(1.6)
        * (1.0 - node.asic_fabrication_tier as f32 * 0.025)
}

fn rack_heat_kw(node: &FacilityNode) -> f32 {
    RACK_HEAT_KW
        * rack_tier_sum(node, rack_heat_multiplier)
        * node.overclock.compute_multiplier().powi(2)
}

fn rack_compute_tflops(node: &FacilityNode) -> f32 {
    BASE_TFLOPS_PER_RACK
        * rack_tier_sum(node, rack_compute_multiplier)
        * (1.0 + node.asic_fabrication_tier as f32 * 0.12)
}

fn rack_specialization_at(node: &FacilityNode, index: usize) -> RackSpecialization {
    node.rack_specializations
        .get(index)
        .copied()
        .unwrap_or(node.rack_specialization)
}

fn rack_specialization_count(node: &FacilityNode, specialization: RackSpecialization) -> u32 {
    (0..node.racks as usize)
        .filter(|index| rack_specialization_at(node, *index) == specialization)
        .count() as u32
}

fn rack_compute_by_specialization(
    node: &FacilityNode,
    factor: fn(RackSpecialization) -> f32,
) -> f32 {
    (0..node.racks as usize)
        .map(|index| {
            let tier = node
                .rack_tiers
                .get(index)
                .copied()
                .unwrap_or(node.rack_tier);
            BASE_TFLOPS_PER_RACK
                * rack_compute_multiplier(tier)
                * (1.0 + node.asic_fabrication_tier as f32 * 0.12)
                * factor(rack_specialization_at(node, index))
        })
        .sum()
}

fn cooling_power_kw_per_unit(tier: CoolingTier) -> f32 {
    match tier {
        CoolingTier::Air => 8.0,
        CoolingTier::DirectToChip => 10.0,
        CoolingTier::Immersion => 12.0,
    }
}

fn renewable_output_kw(node: &FacilityNode, sunlight: f32) -> f32 {
    f32::from(node.solar_arrays) * RenewableKind::SolarArray.capacity_kw() * sunlight
        + f32::from(node.wind_turbines) * RenewableKind::WindTurbine.capacity_kw()
        + f32::from(node.smr_units) * RenewableKind::SmallModularReactor.capacity_kw()
}

fn facility_power_demand_kw(node: &FacilityNode) -> f32 {
    rack_power_kw(node) + node.cooling_units as f32 * cooling_power_kw_per_unit(node.cooling_tier)
}

fn ambient_cooling_factor(id: RegionId) -> f32 {
    (1.0 + (22.0 - id.spec().ambient_c) * 0.035).clamp(0.65, 1.65)
}

fn solar_phase(longitude: f32, world_seconds: f32) -> f32 {
    (world_seconds * std::f32::consts::TAU / 240.0 + longitude.to_radians())
        .rem_euclid(std::f32::consts::TAU)
}

fn solar_irradiance(longitude: f32, world_seconds: f32, weather_delta_c: f32) -> f32 {
    let daylight = solar_phase(longitude, world_seconds).cos().max(0.0);
    (0.04 + daylight * 0.96) * (1.0 - (weather_delta_c / 35.0).clamp(0.0, 0.4))
}

fn load_balance_factor(enabled: bool, temperature_c: f32) -> f32 {
    if !enabled {
        1.0
    } else if temperature_c < 75.0 {
        1.1
    } else if temperature_c >= 85.0 {
        0.75
    } else {
        1.0
    }
}

fn facility_cooling_capacity_kw(node: &FacilityNode, efficiency_bonus: f32) -> f32 {
    node.cooling_units as f32
        * node.cooling_tier.capacity_kw()
        * ambient_cooling_factor(node.id)
        * redundancy_cooling_factor(node.redundancy_tier)
        * efficiency_bonus
}

fn facility_power_capacity_kw(node: &FacilityNode) -> f32 {
    node.psu_tier.clamp(1, 10) as f32 * 120.0 + renewable_output_kw(node, 1.0)
}

fn specialization_compute_factor(specialization: RackSpecialization) -> f32 {
    match specialization {
        RackSpecialization::Training => 0.4,
        RackSpecialization::Inference => 1.0,
        RackSpecialization::Storage => 0.06,
        RackSpecialization::EdgeRouting => 0.55,
    }
}

fn redundancy_cooling_factor(tier: u8) -> f32 {
    1.0 + tier.saturating_sub(1).min(3) as f32 * 0.035
}

fn floor_rack_slots(phase: u8) -> u32 {
    match phase.clamp(1, 4) {
        1 => 3,
        2 => 8,
        3 => 18,
        _ => 36,
    }
}

fn fiber_capacity_gbps(tier: u8) -> f32 {
    100.0 * 2.0_f32.powi(tier.saturating_sub(1).min(9) as i32)
}

fn redundancy_sla_percent(tier: u8) -> f32 {
    match tier.clamp(1, 4) {
        1 => 95.0,
        2 => 99.0,
        3 => 99.9,
        _ => 99.999,
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionId {
    TokyoHq,
    NorthAmerica,
    Europe,
    EastAsia,
    SouthAmerica,
    Africa,
    Oceania,
}

impl RegionId {
    pub const ALL: [Self; 7] = [
        Self::TokyoHq,
        Self::NorthAmerica,
        Self::Europe,
        Self::EastAsia,
        Self::SouthAmerica,
        Self::Africa,
        Self::Oceania,
    ];

    pub const fn spec(self) -> RegionSpec {
        match self {
            Self::TokyoHq => RegionSpec {
                id: Self::TokyoHq,
                name: "Tokyo HQ",
                country: "Japan",
                longitude: 139.69,
                latitude: 35.68,
                ambient_c: 20.0,
                electricity_rate: 0.15,
                unlock_cost: 0.0,
                reputation_required: 0,
            },
            Self::NorthAmerica => RegionSpec {
                id: Self::NorthAmerica,
                name: "North America",
                country: "East and West Coast, USA",
                longitude: -122.33,
                latitude: 47.61,
                ambient_c: 12.0,
                electricity_rate: 0.12,
                unlock_cost: 2_500.0,
                reputation_required: 0,
            },
            Self::Europe => RegionSpec {
                id: Self::Europe,
                name: "Europe",
                country: "Frankfurt, Germany",
                longitude: 8.68,
                latitude: 50.11,
                ambient_c: 10.0,
                electricity_rate: 0.16,
                unlock_cost: 3_500.0,
                reputation_required: 25,
            },
            Self::EastAsia => RegionSpec {
                id: Self::EastAsia,
                name: "India / SEA",
                country: "Mumbai, India",
                longitude: 72.88,
                latitude: 19.08,
                ambient_c: 28.0,
                electricity_rate: 0.13,
                unlock_cost: 5_000.0,
                reputation_required: 50,
            },
            Self::SouthAmerica => RegionSpec {
                id: Self::SouthAmerica,
                name: "South America",
                country: "São Paulo, Brazil",
                longitude: -46.63,
                latitude: -23.55,
                ambient_c: 24.0,
                electricity_rate: 0.10,
                unlock_cost: 7_000.0,
                reputation_required: 100,
            },
            Self::Africa => RegionSpec {
                id: Self::Africa,
                name: "Africa",
                country: "Johannesburg, South Africa",
                longitude: 28.05,
                latitude: -26.20,
                ambient_c: 22.0,
                electricity_rate: 0.09,
                unlock_cost: 9_000.0,
                reputation_required: 180,
            },
            Self::Oceania => RegionSpec {
                id: Self::Oceania,
                name: "Oceania",
                country: "Sydney, Australia",
                longitude: 151.21,
                latitude: -33.87,
                ambient_c: 17.0,
                electricity_rate: 0.14,
                unlock_cost: 12_000.0,
                reputation_required: 300,
            },
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct RegionSpec {
    pub id: RegionId,
    pub name: &'static str,
    pub country: &'static str,
    pub longitude: f32,
    pub latitude: f32,
    pub ambient_c: f32,
    pub electricity_rate: f32,
    pub unlock_cost: f64,
    pub reputation_required: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildingKind {
    GpuRack,
    CoolingUnit,
    Uplink,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RackSpecialization {
    Training,
    #[default]
    Inference,
    Storage,
    EdgeRouting,
}

impl RackSpecialization {
    pub const ALL: [Self; 4] = [
        Self::Training,
        Self::Inference,
        Self::Storage,
        Self::EdgeRouting,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Training => "Training",
            Self::Inference => "Inference",
            Self::Storage => "Storage",
            Self::EdgeRouting => "Edge Routing",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OverclockProfile {
    Eco,
    #[default]
    Balanced,
    Turbo,
    Overdrive,
    Cryogenic,
}

impl OverclockProfile {
    pub const ALL: [Self; 5] = [
        Self::Eco,
        Self::Balanced,
        Self::Turbo,
        Self::Overdrive,
        Self::Cryogenic,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Eco => "Eco · 70%",
            Self::Balanced => "Balanced · 100%",
            Self::Turbo => "Turbo · 125%",
            Self::Overdrive => "Overdrive · 150%",
            Self::Cryogenic => "Cryogenic · 180%",
        }
    }

    const fn compute_multiplier(self) -> f32 {
        match self {
            Self::Eco => 0.70,
            Self::Balanced => 1.0,
            Self::Turbo => 1.25,
            Self::Overdrive => 1.5,
            Self::Cryogenic => 1.8,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoolingTier {
    #[default]
    Air,
    DirectToChip,
    Immersion,
}

impl CoolingTier {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Air => "Air / CRAC",
            Self::DirectToChip => "Direct-to-Chip Liquid",
            Self::Immersion => "Immersion Tank",
        }
    }

    const fn capacity_kw(self) -> f32 {
        match self {
            Self::Air => COOLING_CAPACITY_KW,
            Self::DirectToChip => 105.0,
            Self::Immersion => 175.0,
        }
    }

    const fn upgrade_cost(self) -> f64 {
        match self {
            Self::Air => 0.0,
            Self::DirectToChip => 3_500.0,
            Self::Immersion => 12_000.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewableKind {
    #[default]
    SolarArray,
    WindTurbine,
    SmallModularReactor,
}

impl RenewableKind {
    pub const ALL: [Self; 3] = [
        Self::SolarArray,
        Self::WindTurbine,
        Self::SmallModularReactor,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::SolarArray => "Solar Array",
            Self::WindTurbine => "Wind Turbine",
            Self::SmallModularReactor => "Small Modular Reactor",
        }
    }

    pub const fn cost(self) -> f64 {
        match self {
            Self::SolarArray => 2_500.0,
            Self::WindTurbine => 5_500.0,
            Self::SmallModularReactor => 45_000.0,
        }
    }

    const fn capacity_kw(self) -> f32 {
        match self {
            Self::SolarArray => 65.0,
            Self::WindTurbine => 110.0,
            Self::SmallModularReactor => 800.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwarePurchase {
    RackGeneration,
    IndividualRack(usize),
    AsicFoundry,
    Specialization,
    IndividualSpecialization(usize),
    Psu,
    BackupBank,
    Renewable(RenewableKind),
    Cooling,
    CampusExpansion,
    Redundancy,
    Interconnect,
    Fiber,
    RegionalIncentive,
    SubseaCable(RegionId),
    Firewall,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub struct SubseaCable {
    pub source: RegionId,
    pub destination: RegionId,
    #[serde(default)]
    pub broken_seconds: f32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractKind {
    Training,
    Inference,
}

impl ContractKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Training => "AI Training",
            Self::Inference => "Inference",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContractCategory {
    #[default]
    InferenceSla,
    DedicatedTraining,
    GovernmentDefense,
    MedicalResearch,
    RealTimeGaming,
}

impl ContractCategory {
    pub const ALL: [Self; 5] = [
        Self::InferenceSla,
        Self::DedicatedTraining,
        Self::GovernmentDefense,
        Self::MedicalResearch,
        Self::RealTimeGaming,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::InferenceSla => "Inference SLA",
            Self::DedicatedTraining => "Dedicated Training Cluster",
            Self::GovernmentDefense => "Government Defense",
            Self::MedicalResearch => "Medical Research",
            Self::RealTimeGaming => "Real-Time Gaming",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Contract {
    pub kind: ContractKind,
    pub category: ContractCategory,
    pub required_tflops: f32,
    pub minimum_uptime: f32,
    pub maximum_latency_ms: f32,
    pub required_seconds: f32,
    pub time_limit_seconds: f32,
    pub progress_seconds: f32,
    pub credits_reward: f64,
    pub reputation_reward: u32,
    pub required_tech: Option<TechKind>,
    pub required_region: Option<RegionId>,
    pub difficulty_stars: u8,
    pub recurring: bool,
    pub emergency: bool,
    pub retainer_cycle_seconds: f32,
    pub breach_penalty_credits: f64,
    pub breach_cooldown_seconds: f32,
}

impl Default for Contract {
    fn default() -> Self {
        Self {
            kind: ContractKind::Inference,
            category: ContractCategory::InferenceSla,
            required_tflops: 18.0,
            minimum_uptime: 70.0,
            maximum_latency_ms: 90.0,
            required_seconds: 15.0,
            time_limit_seconds: 60.0,
            progress_seconds: 0.0,
            credits_reward: 1_500.0,
            reputation_reward: 15,
            required_tech: None,
            required_region: None,
            difficulty_stars: 1,
            recurring: false,
            emergency: false,
            retainer_cycle_seconds: 60.0,
            breach_penalty_credits: 100.0,
            breach_cooldown_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ContractManagement {
    pub client_satisfaction: f32,
    pub auto_accept_enabled: bool,
    pub minimum_reward_per_second: f64,
    pub maximum_auto_accept_stars: u8,
    pub pinned_hud: bool,
    pub inactivity_seconds: f32,
    pub black_box_grants_claimed: u32,
    pub trophies: Vec<TrophyKind>,
}

impl Default for ContractManagement {
    fn default() -> Self {
        Self {
            client_satisfaction: 50.0,
            auto_accept_enabled: false,
            minimum_reward_per_second: 1.0,
            maximum_auto_accept_stars: 3,
            pinned_hud: true,
            inactivity_seconds: 0.0,
            black_box_grants_claimed: 0,
            trophies: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrophyKind {
    BillionValuation,
    TrillionValuation,
    HundredThousandTps,
    RivalDominance,
}

impl TrophyKind {
    pub const ALL: [Self; 4] = [
        Self::BillionValuation,
        Self::TrillionValuation,
        Self::HundredThousandTps,
        Self::RivalDominance,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::BillionValuation => "$1B Valuation",
            Self::TrillionValuation => "$1T Valuation",
            Self::HundredThousandTps => "100K Tokens / Second",
            Self::RivalDominance => "Rival Dominance",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectKind {
    GlobalWeatherTwin,
    ProteinFoldingGrid,
    LunarRelay,
}

impl ProjectKind {
    pub const ALL: [Self; 3] = [
        Self::GlobalWeatherTwin,
        Self::ProteinFoldingGrid,
        Self::LunarRelay,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::GlobalWeatherTwin => "Global Weather Twin",
            Self::ProteinFoldingGrid => "Protein Folding Grid",
            Self::LunarRelay => "Lunar Relay",
        }
    }

    pub const fn funding_cost(self) -> f64 {
        match self {
            Self::GlobalWeatherTwin => 25_000.0,
            Self::ProteinFoldingGrid => 40_000.0,
            Self::LunarRelay => 100_000.0,
        }
    }

    pub const fn compute_requirement(self) -> f32 {
        match self {
            Self::GlobalWeatherTwin => 5_000.0,
            Self::ProteinFoldingGrid => 8_000.0,
            Self::LunarRelay => 15_000.0,
        }
    }

    pub const fn reward(self) -> f64 {
        match self {
            Self::GlobalWeatherTwin => 90_000.0,
            Self::ProteinFoldingGrid => 150_000.0,
            Self::LunarRelay => 400_000.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ConsortiumProject {
    pub kind: ProjectKind,
    pub stage: u8,
    pub progress: f32,
    pub active: bool,
    pub completed: bool,
}

impl Default for ConsortiumProject {
    fn default() -> Self {
        Self {
            kind: ProjectKind::GlobalWeatherTwin,
            stage: 0,
            progress: 0.0,
            active: false,
            completed: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StaffRarity {
    #[default]
    Junior,
    Senior,
    Staff,
    Principal,
    Legend,
}

impl StaffRarity {
    pub const ALL: [Self; 5] = [
        Self::Junior,
        Self::Senior,
        Self::Staff,
        Self::Principal,
        Self::Legend,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Junior => "Junior",
            Self::Senior => "Senior",
            Self::Staff => "Staff",
            Self::Principal => "Principal",
            Self::Legend => "Legend",
        }
    }

    const fn salary_multiplier(self) -> f64 {
        match self {
            Self::Junior => 1.0,
            Self::Senior => 1.5,
            Self::Staff => 2.2,
            Self::Principal => 3.4,
            Self::Legend => 5.0,
        }
    }

    const fn perk_multiplier(self) -> f32 {
        match self {
            Self::Junior => 0.75,
            Self::Senior => 0.9,
            Self::Staff => 1.0,
            Self::Principal => 1.15,
            Self::Legend => 1.35,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StaffPerk {
    LiquidCoolingGuru,
    ChipWhisperer,
    PrAce,
    ContractNegotiator,
    SecuritySpecialist,
}

impl StaffPerk {
    pub const fn name(self) -> &'static str {
        match self {
            Self::LiquidCoolingGuru => "Liquid-Cooling Guru",
            Self::ChipWhisperer => "Chip Whisperer",
            Self::PrAce => "PR Ace",
            Self::ContractNegotiator => "Contract Negotiator",
            Self::SecuritySpecialist => "Security Ops",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutiveRole {
    #[default]
    ChiefTechnologyOfficer,
    ChiefFinancialOfficer,
    ChiefOperatingOfficer,
}

impl ExecutiveRole {
    pub const ALL: [Self; 3] = [
        Self::ChiefTechnologyOfficer,
        Self::ChiefFinancialOfficer,
        Self::ChiefOperatingOfficer,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ChiefTechnologyOfficer => "CTO",
            Self::ChiefFinancialOfficer => "CFO",
            Self::ChiefOperatingOfficer => "COO",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct StaffMember {
    pub id: u64,
    pub name: String,
    pub kind: StaffKind,
    pub rarity: StaffRarity,
    pub perk: StaffPerk,
    pub assigned_region: Option<RegionId>,
    pub executive_role: Option<ExecutiveRole>,
    pub level: u8,
    pub morale: f32,
    pub burnout: f32,
}

impl Default for StaffMember {
    fn default() -> Self {
        Self {
            id: 0,
            name: "New Specialist".to_owned(),
            kind: StaffKind::ResearchScientist,
            rarity: StaffRarity::Junior,
            perk: StaffPerk::ContractNegotiator,
            assigned_region: None,
            executive_role: None,
            level: 1,
            morale: 100.0,
            burnout: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct StaffCandidate {
    pub member: StaffMember,
    pub signing_bonus: f64,
}

impl Default for StaffCandidate {
    fn default() -> Self {
        Self {
            member: StaffMember::default(),
            signing_bonus: 1_000.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct StaffManagement {
    pub roster: Vec<StaffMember>,
    pub candidates: Vec<StaffCandidate>,
    pub office_level: u8,
    pub salary_multiplier: f32,
    pub crunch_mode: bool,
    pub academy_enabled: bool,
    pub auto_recruit: bool,
    pub refresh_seconds: f32,
    pub academy_seconds: f32,
    pub auto_recruit_seconds: f32,
    pub strike_check_seconds: f32,
    pub strike_remaining_seconds: f32,
    pub next_member_id: u64,
    pub next_candidate_id: u64,
}

impl Default for StaffManagement {
    fn default() -> Self {
        Self {
            roster: Vec::new(),
            candidates: initial_staff_candidates(),
            office_level: 1,
            salary_multiplier: 1.0,
            crunch_mode: false,
            academy_enabled: false,
            auto_recruit: false,
            refresh_seconds: 0.0,
            academy_seconds: 0.0,
            auto_recruit_seconds: 0.0,
            strike_check_seconds: 0.0,
            strike_remaining_seconds: 0.0,
            next_member_id: 1,
            next_candidate_id: 20_000,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    SmallLanguageModel,
    GeneralAssistant,
    FrontierReasoner,
}

impl ModelKind {
    pub const ALL: [Self; 3] = [
        Self::SmallLanguageModel,
        Self::GeneralAssistant,
        Self::FrontierReasoner,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::SmallLanguageModel => "Small Language Model",
            Self::GeneralAssistant => "General Assistant",
            Self::FrontierReasoner => "Frontier Reasoner",
        }
    }

    const fn training_seconds(self) -> f32 {
        match self {
            Self::SmallLanguageModel => 90.0,
            Self::GeneralAssistant => 240.0,
            Self::FrontierReasoner => 600.0,
        }
    }

    const fn reward_multiplier(self) -> f32 {
        match self {
            Self::SmallLanguageModel => 0.05,
            Self::GeneralAssistant => 0.10,
            Self::FrontierReasoner => 0.20,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TechKind {
    LiquidImmersionCooling,
    OpticalInterconnects,
    NextGenerationGpus,
    CryogenicCooling,
    SolidStateMicroReactors,
    PredictiveFailureAi,
    CoolingOptimization,
    ChipletPackaging,
    QuantumErrorCorrection,
    ComputeOptimization,
    AlgorithmicEfficiency,
    FlashAttention,
    SparseActivation,
    AutomatedDataScrubbing,
    SpeculativeDecoding,
    SelfImprovingCompiler,
    DynamicLoadBalancing,
    GlobalCdnEdgeCaching,
    CarbonCaptureCredits,
    PatentLicensing,
    IndustrialEspionageDefense,
}

impl TechKind {
    pub const ALL: [Self; 21] = [
        Self::LiquidImmersionCooling,
        Self::OpticalInterconnects,
        Self::NextGenerationGpus,
        Self::CryogenicCooling,
        Self::SolidStateMicroReactors,
        Self::PredictiveFailureAi,
        Self::CoolingOptimization,
        Self::ChipletPackaging,
        Self::QuantumErrorCorrection,
        Self::ComputeOptimization,
        Self::AlgorithmicEfficiency,
        Self::FlashAttention,
        Self::SparseActivation,
        Self::AutomatedDataScrubbing,
        Self::SpeculativeDecoding,
        Self::SelfImprovingCompiler,
        Self::DynamicLoadBalancing,
        Self::GlobalCdnEdgeCaching,
        Self::CarbonCaptureCredits,
        Self::PatentLicensing,
        Self::IndustrialEspionageDefense,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::LiquidImmersionCooling => "Liquid Immersion Cooling",
            Self::OpticalInterconnects => "Photonic Interconnects",
            Self::NextGenerationGpus => "Next-Generation GPUs",
            Self::CryogenicCooling => "Cryo-Cooling Breakthrough",
            Self::SolidStateMicroReactors => "Solid-State Micro-Reactors",
            Self::PredictiveFailureAi => "Predictive Failure AI",
            Self::CoolingOptimization => "Cooling Optimization",
            Self::ChipletPackaging => "Chiplet Packaging",
            Self::QuantumErrorCorrection => "Quantum Error Correction",
            Self::ComputeOptimization => "Compute Optimization",
            Self::AlgorithmicEfficiency => "Algorithmic Efficiency",
            Self::FlashAttention => "Flash Attention",
            Self::SparseActivation => "Sparse Activation",
            Self::AutomatedDataScrubbing => "Automated Data Scrubbing",
            Self::SpeculativeDecoding => "Speculative Decoding",
            Self::SelfImprovingCompiler => "Self-Improving Compiler",
            Self::DynamicLoadBalancing => "Dynamic Load Balancing",
            Self::GlobalCdnEdgeCaching => "Global CDN Edge Caching",
            Self::CarbonCaptureCredits => "Carbon Capture Credits",
            Self::PatentLicensing => "Patent Licensing",
            Self::IndustrialEspionageDefense => "Industrial Espionage Defense",
        }
    }

    pub const fn reputation_required(self) -> u32 {
        match self {
            Self::LiquidImmersionCooling => 15,
            Self::OpticalInterconnects => 40,
            Self::NextGenerationGpus => 75,
            Self::CryogenicCooling | Self::QuantumErrorCorrection => 200,
            Self::IndustrialEspionageDefense | Self::SelfImprovingCompiler => 100,
            _ => 0,
        }
    }

    pub const fn research_cost(self) -> f64 {
        match self {
            Self::LiquidImmersionCooling => 150.0,
            Self::OpticalInterconnects => 180.0,
            Self::NextGenerationGpus => 200.0,
            Self::CryogenicCooling => 500.0,
            Self::SolidStateMicroReactors => 300.0,
            Self::PredictiveFailureAi => 180.0,
            Self::CoolingOptimization => 300.0,
            Self::ChipletPackaging => 250.0,
            Self::QuantumErrorCorrection => 1_000.0,
            Self::ComputeOptimization => 300.0,
            Self::AlgorithmicEfficiency => 100.0,
            Self::FlashAttention => 150.0,
            Self::SparseActivation => 250.0,
            Self::AutomatedDataScrubbing => 120.0,
            Self::SpeculativeDecoding => 300.0,
            Self::SelfImprovingCompiler => 500.0,
            Self::DynamicLoadBalancing => 220.0,
            Self::GlobalCdnEdgeCaching => 350.0,
            Self::CarbonCaptureCredits => 180.0,
            Self::PatentLicensing => 200.0,
            Self::IndustrialEspionageDefense => 450.0,
        }
    }

    pub const fn branch(self) -> TechBranch {
        match self {
            Self::NextGenerationGpus
            | Self::ChipletPackaging
            | Self::QuantumErrorCorrection
            | Self::ComputeOptimization => TechBranch::ComputeHardware,
            Self::LiquidImmersionCooling
            | Self::CryogenicCooling
            | Self::SolidStateMicroReactors
            | Self::PredictiveFailureAi
            | Self::CoolingOptimization => TechBranch::ThermalEnergy,
            Self::AlgorithmicEfficiency
            | Self::FlashAttention
            | Self::SparseActivation
            | Self::AutomatedDataScrubbing
            | Self::SpeculativeDecoding
            | Self::SelfImprovingCompiler => TechBranch::AlgorithmsData,
            Self::OpticalInterconnects
            | Self::DynamicLoadBalancing
            | Self::GlobalCdnEdgeCaching => TechBranch::Networking,
            Self::CarbonCaptureCredits
            | Self::PatentLicensing
            | Self::IndustrialEspionageDefense => TechBranch::CorporateFinance,
        }
    }

    pub const fn prerequisites(self) -> &'static [Self] {
        match self {
            Self::CryogenicCooling | Self::CoolingOptimization => &[Self::LiquidImmersionCooling],
            Self::SolidStateMicroReactors => &[Self::CarbonCaptureCredits],
            Self::PredictiveFailureAi => &[Self::LiquidImmersionCooling],
            Self::ChipletPackaging => &[Self::NextGenerationGpus],
            Self::QuantumErrorCorrection => &[Self::ChipletPackaging, Self::AlgorithmicEfficiency],
            Self::FlashAttention => &[Self::AlgorithmicEfficiency],
            Self::SparseActivation => &[Self::FlashAttention],
            Self::SpeculativeDecoding => &[Self::SparseActivation],
            Self::SelfImprovingCompiler => &[Self::AlgorithmicEfficiency],
            Self::DynamicLoadBalancing | Self::GlobalCdnEdgeCaching => {
                &[Self::OpticalInterconnects]
            }
            Self::IndustrialEspionageDefense => &[Self::PatentLicensing],
            _ => &[],
        }
    }

    pub const fn repeatable(self) -> bool {
        matches!(
            self,
            Self::AlgorithmicEfficiency | Self::ComputeOptimization | Self::CoolingOptimization
        )
    }

    pub const fn maximum_level(self) -> u32 {
        match self {
            Self::AlgorithmicEfficiency => 10,
            Self::ComputeOptimization | Self::CoolingOptimization => u32::MAX,
            _ => 1,
        }
    }

    pub const fn benefit(self) -> &'static str {
        match self {
            Self::LiquidImmersionCooling => "+35% cooling efficiency",
            Self::OpticalInterconnects => "-50% global network latency",
            Self::NextGenerationGpus => "+25% compute output",
            Self::CryogenicCooling => "180% overclock with zero wear",
            Self::SolidStateMicroReactors => "unlock zero-emission micro-reactors",
            Self::PredictiveFailureAi => "30-second thermal failure warnings",
            Self::CoolingOptimization => "+3% cooling efficiency per level",
            Self::ChipletPackaging => "-20% GPU rack build cost",
            Self::QuantumErrorCorrection => "unlock models above 100T parameters",
            Self::ComputeOptimization => "+2% compute per level",
            Self::AlgorithmicEfficiency => "+10% model training speed per level",
            Self::FlashAttention => "-25% model VRAM usage",
            Self::SparseActivation => "unlock MoE and reduce inference costs 40%",
            Self::AutomatedDataScrubbing => "cleaner data, fewer training divergences",
            Self::SpeculativeDecoding => "2× inference tokens per second",
            Self::SelfImprovingCompiler => "+1% efficiency compounding each in-game day",
            Self::DynamicLoadBalancing => "shift inference load to cool hubs",
            Self::GlobalCdnEdgeCaching => "+20% API revenue from non-owned regions",
            Self::CarbonCaptureCredits => "earn rebates from surplus green power",
            Self::PatentLicensing => "research milestones earn rival royalties",
            Self::IndustrialEspionageDefense => "protect unpatented research",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TechBranch {
    ComputeHardware,
    ThermalEnergy,
    AlgorithmsData,
    Networking,
    CorporateFinance,
}

impl TechBranch {
    pub const ALL: [Self; 5] = [
        Self::ComputeHardware,
        Self::ThermalEnergy,
        Self::AlgorithmsData,
        Self::Networking,
        Self::CorporateFinance,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ComputeHardware => "Compute Hardware",
            Self::ThermalEnergy => "Thermal & Energy",
            Self::AlgorithmsData => "Algorithms & Data",
            Self::Networking => "Networking",
            Self::CorporateFinance => "Corporate / Finance",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResearchNodeStatus {
    Locked,
    Available,
    Queued,
    Researching,
    Completed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ResearchState {
    pub points: f64,
    pub points_per_second: f64,
    pub queue: Vec<TechKind>,
    pub progress_points: f64,
    pub funding: f32,
    pub algorithmic_efficiency_level: u32,
    pub compute_optimization_level: u32,
    pub cooling_optimization_level: u32,
    pub compiler_seconds: f64,
    pub compiler_efficiency: f32,
    pub patents_filed: u32,
    pub unpatented_tech: Vec<TechKind>,
    pub espionage_timer: f32,
}

impl Default for ResearchState {
    fn default() -> Self {
        Self {
            points: 0.0,
            points_per_second: 0.0,
            queue: Vec::new(),
            progress_points: 0.0,
            funding: 0.0,
            algorithmic_efficiency_level: 0,
            compute_optimization_level: 0,
            cooling_optimization_level: 0,
            compiler_seconds: 0.0,
            compiler_efficiency: 1.0,
            patents_filed: 0,
            unpatented_tech: Vec::new(),
            espionage_timer: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StaffKind {
    ThermalEngineer,
    SiteReliabilityEngineer,
    PowerAnalyst,
    MaintenanceCrew,
    ResearchScientist,
    Negotiator,
    SecurityOps,
}

impl StaffKind {
    pub const ALL: [Self; 7] = [
        Self::ThermalEngineer,
        Self::SiteReliabilityEngineer,
        Self::PowerAnalyst,
        Self::MaintenanceCrew,
        Self::ResearchScientist,
        Self::Negotiator,
        Self::SecurityOps,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::ThermalEngineer => "Thermal Engineer",
            Self::SiteReliabilityEngineer => "SRE",
            Self::PowerAnalyst => "Power Analyst",
            Self::MaintenanceCrew => "Maintenance Crew",
            Self::ResearchScientist => "ML Researcher",
            Self::Negotiator => "Contract Negotiator",
            Self::SecurityOps => "Security Ops",
        }
    }

    const fn base_cost(self) -> f64 {
        match self {
            Self::ThermalEngineer => 3_000.0,
            Self::SiteReliabilityEngineer => 4_000.0,
            Self::PowerAnalyst => 3_500.0,
            Self::MaintenanceCrew => 4_500.0,
            Self::ResearchScientist => 5_500.0,
            Self::Negotiator => 4_000.0,
            Self::SecurityOps => 4_500.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RivalStrategy {
    #[default]
    Aggressive,
    Eco,
    OpenSource,
    SafetyFirst,
    Enterprise,
}

impl RivalStrategy {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Aggressive => "Aggressive",
            Self::Eco => "Eco",
            Self::OpenSource => "Open-Source",
            Self::SafetyFirst => "Safety-First",
            Self::Enterprise => "Enterprise",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RivalDifficulty {
    Sandbox,
    #[default]
    Balanced,
    Cutthroat,
    Singularity,
}

impl RivalDifficulty {
    pub const ALL: [Self; 4] = [
        Self::Sandbox,
        Self::Balanced,
        Self::Cutthroat,
        Self::Singularity,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Sandbox => "Sandbox",
            Self::Balanced => "Balanced",
            Self::Cutthroat => "Cutthroat",
            Self::Singularity => "Singularity",
        }
    }

    const fn growth_multiplier(self) -> f64 {
        match self {
            Self::Sandbox => 0.4,
            Self::Balanced => 1.0,
            Self::Cutthroat => 1.65,
            Self::Singularity => 2.5,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct RivalHub {
    pub region: RegionId,
    pub racks: u32,
    pub level: u8,
    pub compute_tflops: f32,
    pub operational: bool,
    #[serde(default)]
    pub latitude: Option<f64>,
    #[serde(default)]
    pub longitude: Option<f64>,
}

impl RivalHub {
    pub fn coordinates(&self) -> (f64, f64) {
        match (self.latitude, self.longitude) {
            (Some(latitude), Some(longitude))
                if latitude.is_finite()
                    && longitude.is_finite()
                    && (-90.0..=90.0).contains(&latitude)
                    && (-180.0..=180.0).contains(&longitude) =>
            {
                (latitude, longitude)
            }
            _ => {
                let spec = self.region.spec();
                (f64::from(spec.latitude), f64::from(spec.longitude))
            }
        }
    }
}

impl Default for RivalHub {
    fn default() -> Self {
        Self {
            region: RegionId::EastAsia,
            racks: 2,
            level: 1,
            compute_tflops: 96.0,
            operational: true,
            latitude: None,
            longitude: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct PlayerDataCenter {
    pub latitude: f64,
    pub longitude: f64,
    pub level: u8,
}

impl Default for PlayerDataCenter {
    fn default() -> Self {
        Self {
            latitude: 0.0,
            longitude: 0.0,
            level: 1,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct RivalModel {
    pub name: String,
    pub version: String,
    pub elo: u16,
    pub open_source: bool,
}

impl Default for RivalModel {
    fn default() -> Self {
        Self {
            name: "Foundation".to_owned(),
            version: "v1.0".to_owned(),
            elo: 800,
            open_source: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Rival {
    pub name: String,
    pub logo: String,
    pub color: [u8; 3],
    pub headquarters: RegionId,
    pub strategy: RivalStrategy,
    pub valuation: f64,
    pub growth_per_second: f64,
    pub hubs: Vec<RivalHub>,
    pub models: Vec<RivalModel>,
    pub api_price: f32,
    pub revenue_per_second: f64,
    pub next_expansion_seconds: f32,
    pub next_release_seconds: f32,
    pub outage_check_seconds: f32,
    pub outage_remaining_seconds: f32,
    pub cash: f64,
    pub talent: u32,
    pub patents: u32,
    pub release_count: u32,
    pub active: bool,
    pub acquisitions: u32,
}

impl Default for Rival {
    fn default() -> Self {
        Self {
            name: "Unknown AI".to_owned(),
            logo: "?".to_owned(),
            color: [148, 163, 184],
            headquarters: RegionId::EastAsia,
            strategy: RivalStrategy::Aggressive,
            valuation: 0.0,
            growth_per_second: 0.0,
            hubs: Vec::new(),
            models: Vec::new(),
            api_price: 20.0,
            revenue_per_second: 0.0,
            next_expansion_seconds: 120.0,
            next_release_seconds: 180.0,
            outage_check_seconds: 0.0,
            outage_remaining_seconds: 0.0,
            cash: 0.0,
            talent: 4,
            patents: 0,
            release_count: 0,
            active: true,
            acquisitions: 0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct MarketHeadline {
    pub seconds_ago: f32,
    pub text: String,
    pub color: [u8; 3],
}

impl Default for MarketHeadline {
    fn default() -> Self {
        Self {
            seconds_ago: 0.0,
            text: String::new(),
            color: [148, 163, 184],
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct TalentOffer {
    pub rival_index: usize,
    pub staff: StaffKind,
    pub salary_offer: f64,
    pub remaining_seconds: f32,
}

impl Default for TalentOffer {
    fn default() -> Self {
        Self {
            rival_index: 0,
            staff: StaffKind::ResearchScientist,
            salary_offer: 0.0,
            remaining_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ComputeAlliance {
    pub rival_index: usize,
    pub compute_tflops: f32,
    pub remaining_seconds: f32,
}

impl Default for ComputeAlliance {
    fn default() -> Self {
        Self {
            rival_index: 0,
            compute_tflops: 0.0,
            remaining_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct JointVenture {
    pub rival_index: usize,
    pub remaining_seconds: f32,
}

impl Default for JointVenture {
    fn default() -> Self {
        Self {
            rival_index: 0,
            remaining_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct MarketContract {
    pub title: String,
    pub payout: f64,
    pub compute_required: f32,
    pub max_latency_ms: f32,
    pub remaining_seconds: f32,
    pub bidder: Option<usize>,
    pub bid_amount: f64,
    pub progress_seconds: f32,
}

impl Default for MarketContract {
    fn default() -> Self {
        Self {
            title: "Global inference deployment".to_owned(),
            payout: 25_000.0,
            compute_required: 80.0,
            max_latency_ms: 80.0,
            remaining_seconds: 180.0,
            bidder: None,
            bid_amount: 0.0,
            progress_seconds: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ValuationSnapshot {
    pub player: f64,
    pub rivals: Vec<f64>,
}

impl Default for ValuationSnapshot {
    fn default() -> Self {
        Self {
            player: 0.0,
            rivals: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct RivalInvestment {
    pub rival_index: usize,
    pub amount: f64,
}

impl Default for RivalInvestment {
    fn default() -> Self {
        Self {
            rival_index: 0,
            amount: 0.0,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct MarketState {
    pub difficulty: RivalDifficulty,
    pub api_price: f32,
    pub headlines: Vec<MarketHeadline>,
    pub elapsed_seconds: f64,
    pub history_timer: f32,
    pub price_war_timer: f32,
    pub valuation_history: Vec<ValuationSnapshot>,
    pub gpu_shortage_remaining_seconds: f32,
    pub gpu_shortage_check_seconds: f32,
    pub outage_demand_remaining_seconds: f32,
    pub pr_campaign_remaining_seconds: f32,
    pub pr_demand_bonus: f32,
    pub buyback_remaining_seconds: f32,
    pub buyback_compute_bonus: f32,
    pub pending_poach: Option<TalentOffer>,
    pub poach_check_seconds: f32,
    pub alliance: Option<ComputeAlliance>,
    pub joint_venture: Option<JointVenture>,
    pub market_contracts: Vec<MarketContract>,
    pub investments: Vec<RivalInvestment>,
    pub chip_auction_remaining_seconds: f32,
    pub chip_auction_rival: Option<usize>,
    pub antitrust_timer: f32,
}

impl Default for MarketState {
    fn default() -> Self {
        Self {
            difficulty: RivalDifficulty::Balanced,
            api_price: 20.0,
            headlines: vec![MarketHeadline {
                text: "Global AI market opens for business.".to_owned(),
                color: [34, 211, 238],
                ..MarketHeadline::default()
            }],
            elapsed_seconds: 0.0,
            history_timer: 0.0,
            price_war_timer: 0.0,
            valuation_history: Vec::new(),
            gpu_shortage_remaining_seconds: 0.0,
            gpu_shortage_check_seconds: 0.0,
            outage_demand_remaining_seconds: 0.0,
            pr_campaign_remaining_seconds: 0.0,
            pr_demand_bonus: 0.0,
            buyback_remaining_seconds: 0.0,
            buyback_compute_bonus: 0.0,
            pending_poach: None,
            poach_check_seconds: 0.0,
            alliance: None,
            joint_venture: None,
            market_contracts: initial_contract_auctions(),
            investments: Vec::new(),
            chip_auction_remaining_seconds: 0.0,
            chip_auction_rival: None,
            antitrust_timer: 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PrCampaign {
    Keynote,
    Benchmark,
    AdBlitz,
}

impl PrCampaign {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Keynote => "Product Keynote",
            Self::Benchmark => "Benchmark Campaign",
            Self::AdBlitz => "Global Ad Blitz",
        }
    }

    pub const fn cost(self) -> f64 {
        match self {
            Self::Keynote => 8_000.0,
            Self::Benchmark => 12_000.0,
            Self::AdBlitz => 18_000.0,
        }
    }

    pub const fn demand_bonus(self) -> f32 {
        match self {
            Self::Keynote => 0.20,
            Self::Benchmark => 0.30,
            Self::AdBlitz => 0.45,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct ModelTraining {
    model: ModelKind,
    progress_seconds: f32,
    allocation: f32,
}

#[derive(Clone, Debug)]
pub enum SimulationEvent {
    ContractCompleted(f64),
    ContractFailed,
    ContractBreached(String, f64),
    ContractRetainerPaid(f64),
    ContractAutoAccepted(String),
    ConsortiumStageCompleted(ProjectKind, u8),
    ConsortiumProjectCompleted(ProjectKind, f64),
    TrophyEarned(TrophyKind),
    StaffStrike,
    StaffResigned(String),
    ModelCompleted(ModelKind),
    FrontierModelCompleted(u64),
    TrainingDiverged(u64),
    ModelBreakthrough(u64),
    ModelPrDisaster(u64, f64),
    NodeOverheated(RegionId),
    NodeRecovered(RegionId),
    PowerBreakerTrip(RegionId),
    GridOutage(RegionId),
    GridRestored(RegionId),
    NetworkAttack(RegionId),
    OverclockThermalSpike(RegionId),
    ResearchCompleted(TechKind),
    PredictiveFailure(RegionId, f32),
    WeatherEvent(RegionId, f32, f32),
    TechnologyStolen(TechKind),
    RivalExpanded(String, RegionId),
    RivalModelReleased(String, String, u16),
    RivalOutage(String),
    RivalWonMarketContract(String, String),
    RivalWonChipAuction(String),
    GpuShortage,
    TalentPoaching,
    MarketAuctionFailed(String),
    JointVentureCompleted(String),
    AntitrustScrutiny,
    GlobalBlackout(f32),
    GlobalBlackoutEnded,
    SolarStormFiberCut(Option<usize>),
    MacroCycleChanged(MacroCycle),
    EmergencyBailout(f64),
    AchievementUnlocked(AchievementId),
    GovernorThrottled(RegionId),
    GovernorRestored(RegionId),
    AgiCrisisTriggered,
    AgiCrisisResolved,
    ScenarioCompleted(ScenarioKind, f64),
    ScenarioFailed(ScenarioKind),
    BoardReportReady(BoardReport),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct FacilityNode {
    pub id: RegionId,
    pub owned: bool,
    pub racks: u32,
    pub cooling_units: u32,
    pub uplinks: u32,
    pub level: u8,
    pub temperature_c: f32,
    pub operational: bool,
    pub rack_tier: u8,
    pub rack_tiers: Vec<u8>,
    pub asic_fabrication_tier: u8,
    pub rack_specialization: RackSpecialization,
    pub rack_specializations: Vec<RackSpecialization>,
    pub psu_tier: u8,
    pub backup_banks: u8,
    pub solar_arrays: u8,
    pub wind_turbines: u8,
    pub smr_units: u8,
    pub cooling_tier: CoolingTier,
    pub overclock: OverclockProfile,
    pub wear: f32,
    pub floor_phase: u8,
    pub redundancy_tier: u8,
    pub interconnect_tier: u8,
    pub fiber_tier: u8,
    pub security_tier: u8,
    pub incentive_remaining_seconds: f32,
    pub grid_outage_check_seconds: f32,
    pub grid_outage_remaining_seconds: f32,
    pub ups_remaining_seconds: f32,
    pub power_tripped: bool,
    pub ddos_check_seconds: f32,
    pub ddos_remaining_seconds: f32,
    pub predictive_warning_cooldown: f32,
    pub weather_remaining_seconds: f32,
    pub weather_check_seconds: f32,
    pub weather_delta_c: f32,
    pub auto_overclock_governor: bool,
    pub governor_target_overclock: Option<OverclockProfile>,
}

impl Default for FacilityNode {
    fn default() -> Self {
        Self {
            id: RegionId::TokyoHq,
            owned: false,
            racks: 0,
            cooling_units: 0,
            uplinks: 0,
            level: 1,
            temperature_c: 20.0,
            operational: true,
            rack_tier: 1,
            rack_tiers: Vec::new(),
            asic_fabrication_tier: 0,
            rack_specialization: RackSpecialization::Inference,
            rack_specializations: Vec::new(),
            psu_tier: 1,
            backup_banks: 0,
            solar_arrays: 0,
            wind_turbines: 0,
            smr_units: 0,
            cooling_tier: CoolingTier::Air,
            overclock: OverclockProfile::Balanced,
            wear: 0.0,
            floor_phase: 1,
            redundancy_tier: 1,
            interconnect_tier: 1,
            fiber_tier: 1,
            security_tier: 0,
            incentive_remaining_seconds: 0.0,
            grid_outage_check_seconds: 0.0,
            grid_outage_remaining_seconds: 0.0,
            ups_remaining_seconds: 0.0,
            power_tripped: false,
            ddos_check_seconds: 0.0,
            ddos_remaining_seconds: 0.0,
            predictive_warning_cooldown: 0.0,
            weather_remaining_seconds: 0.0,
            weather_check_seconds: 0.0,
            weather_delta_c: 0.0,
            auto_overclock_governor: false,
            governor_target_overclock: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NodeStats {
    pub power_kw: f32,
    pub temperature_c: f32,
    pub tokens_per_second: f64,
    pub net_income_per_second: f64,
    pub compute_tflops: f32,
    pub operational: bool,
    pub power_capacity_kw: f32,
    pub power_load_percent: f32,
    pub grid_import_kw: f32,
    pub renewable_kw: f32,
    pub cooling_capacity_kw: f32,
    pub wear_percent: f32,
    pub fiber_capacity_gbps: f32,
    pub uptime_sla_percent: f32,
    pub latency_ms: f32,
    pub power_tripped: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Simulation {
    pub credits: f64,
    pub reputation: u32,
    pub nodes: Vec<FacilityNode>,
    #[serde(default)]
    pub player_data_centers: Vec<PlayerDataCenter>,
    #[serde(default)]
    pub prestige_shards: u64,
    #[serde(default = "initial_contracts")]
    pub contract_offers: Vec<Contract>,
    #[serde(default)]
    pub active_contract: Option<Contract>,
    #[serde(default)]
    contract_cycle: u32,
    #[serde(default)]
    pub contract_management: ContractManagement,
    #[serde(default = "initial_projects")]
    pub consortium_projects: Vec<ConsortiumProject>,
    #[serde(default)]
    pub trained_models: Vec<ModelKind>,
    #[serde(default)]
    active_training: Option<ModelTraining>,
    #[serde(default)]
    pub unlocked_tech: Vec<TechKind>,
    #[serde(default)]
    pub staff: Vec<(StaffKind, u32)>,
    #[serde(default)]
    pub staff_management: StaffManagement,
    #[serde(default = "initial_rivals")]
    pub rivals: Vec<Rival>,
    #[serde(default)]
    pub market: MarketState,
    #[serde(default)]
    pub model_lab: ModelLab,
    #[serde(default)]
    pub research: ResearchState,
    #[serde(default)]
    pub subsea_cables: Vec<SubseaCable>,
    #[serde(default = "event_seed")]
    event_rng_state: u64,
    training_seconds: f32,
    #[serde(default)]
    pub day_time_seconds: f32,
    #[serde(default)]
    pub boosts: BoostState,
    #[serde(default)]
    pub redeemed_codes: Vec<String>,
    #[serde(default)]
    pub streak: StreakState,
    #[serde(default)]
    pub seasonal_winter_enabled: bool,
    #[serde(default)]
    pub global_blackout_seconds: f32,
    #[serde(default)]
    blackout_check_seconds: f32,
    #[serde(default)]
    pub solar_storm_seconds: f32,
    #[serde(default)]
    solar_storm_check_seconds: f32,
    #[serde(default)]
    pub macro_cycle: MacroCycle,
    #[serde(default = "default_macro_cycle_seconds")]
    macro_cycle_seconds: f32,
    #[serde(default)]
    pub loans: LoanState,
    #[serde(default)]
    pub bailout_cooldown_seconds: f32,
    #[serde(default)]
    pub prestige_perks: PrestigePerks,
    #[serde(default)]
    pub prestige_count: u32,
    #[serde(default)]
    pub achievements: Vec<AchievementId>,
    #[serde(default)]
    pub contracts_completed_count: u32,
    #[serde(default)]
    pub outages_survived: u32,
    #[serde(default)]
    pub storms_survived: u32,
    #[serde(default)]
    pub debt_repaid_count: u32,
    #[serde(default)]
    pub boosts_used_count: u32,
    #[serde(default)]
    pub sandbox_mode: bool,
    #[serde(default)]
    pub balance_pack: BalancePack,
    #[serde(default)]
    pub analytics: AnalyticsHistory,
    #[serde(skip)]
    pub last_profit_breakdown: ProfitBreakdown,
    #[serde(default)]
    pub blueprints: Vec<HubBlueprint>,
    #[serde(default)]
    pub smart_power_arbitrage: bool,
    #[serde(default)]
    pub orbital_dc: OrbitalDataCenter,
    #[serde(default)]
    pub undersea_dc: UnderseaDataCenter,
    #[serde(default)]
    pub agi_crisis: AgiCrisisState,
    #[serde(default)]
    pub scenario: ScenarioState,
    #[serde(default)]
    weekly_report_seconds: f32,
    #[serde(default = "default_week_one")]
    weekly_report_week: u32,
    #[serde(default)]
    last_week_valuation: f64,
    #[serde(default)]
    pub pending_board_report: Option<BoardReport>,
    #[serde(default)]
    pub branding: PlayerBranding,
}

fn default_week_one() -> u32 {
    1
}

fn default_macro_cycle_seconds() -> f32 {
    180.0
}

#[derive(Deserialize, Serialize)]
struct SaveFile {
    version: u32,
    #[serde(default)]
    last_saved_unix_secs: u64,
    simulation: Simulation,
}

impl Simulation {
    pub fn new() -> Self {
        Self {
            credits: 1_000.0,
            reputation: 0,
            nodes: RegionId::ALL
                .into_iter()
                .map(|id| FacilityNode {
                    id,
                    owned: id == RegionId::TokyoHq,
                    racks: u32::from(id == RegionId::TokyoHq),
                    cooling_units: u32::from(id == RegionId::TokyoHq),
                    uplinks: u32::from(id == RegionId::TokyoHq),
                    level: u8::from(id == RegionId::TokyoHq),
                    temperature_c: id.spec().ambient_c + 11.0,
                    operational: true,
                    rack_tiers: if id == RegionId::TokyoHq {
                        vec![1]
                    } else {
                        Vec::new()
                    },
                    rack_specializations: if id == RegionId::TokyoHq {
                        vec![RackSpecialization::Inference]
                    } else {
                        Vec::new()
                    },
                    ..FacilityNode::default()
                })
                .collect(),
            player_data_centers: Vec::new(),
            prestige_shards: 0,
            contract_offers: initial_contracts(),
            active_contract: None,
            contract_cycle: 0,
            contract_management: ContractManagement::default(),
            consortium_projects: initial_projects(),
            trained_models: Vec::new(),
            active_training: None,
            unlocked_tech: Vec::new(),
            staff: Vec::new(),
            staff_management: StaffManagement::default(),
            rivals: initial_rivals(),
            market: MarketState::default(),
            model_lab: ModelLab::default(),
            research: ResearchState::default(),
            subsea_cables: Vec::new(),
            event_rng_state: event_seed(),
            training_seconds: 0.0,
            day_time_seconds: 60.0,
            boosts: BoostState::default(),
            redeemed_codes: Vec::new(),
            streak: StreakState::default(),
            seasonal_winter_enabled: false,
            global_blackout_seconds: 0.0,
            blackout_check_seconds: 0.0,
            solar_storm_seconds: 0.0,
            solar_storm_check_seconds: 0.0,
            macro_cycle: MacroCycle::Normal,
            macro_cycle_seconds: default_macro_cycle_seconds(),
            loans: LoanState::default(),
            bailout_cooldown_seconds: 0.0,
            prestige_perks: PrestigePerks::default(),
            prestige_count: 0,
            achievements: Vec::new(),
            contracts_completed_count: 0,
            outages_survived: 0,
            storms_survived: 0,
            debt_repaid_count: 0,
            boosts_used_count: 0,
            sandbox_mode: false,
            balance_pack: BalancePack::default(),
            analytics: AnalyticsHistory::default(),
            last_profit_breakdown: ProfitBreakdown::default(),
            blueprints: Vec::new(),
            smart_power_arbitrage: false,
            orbital_dc: OrbitalDataCenter::default(),
            undersea_dc: UnderseaDataCenter::default(),
            agi_crisis: AgiCrisisState::default(),
            scenario: ScenarioState::default(),
            weekly_report_seconds: 0.0,
            weekly_report_week: 1,
            last_week_valuation: 1_000.0,
            pending_board_report: None,
            branding: PlayerBranding::default(),
        }
    }

    pub fn tick(&mut self, delta_seconds: f32) -> Vec<SimulationEvent> {
        if !delta_seconds.is_finite() || delta_seconds <= 0.0 {
            return Vec::new();
        }

        let mut events = Vec::new();
        let mut net_income = 0.0;
        let mut any_compute_online = false;
        let mut cluster_compute_tflops = 0.0;
        let mut training_compute_tflops = 0.0;
        let compute_multiplier = self.compute_multiplier();
        let cooling_bonus = self.cooling_efficiency_bonus();
        let power_cost_multiplier = self.power_cost_multiplier();
        let training_allocation =
            (self.training_allocation() + self.model_lab.active_allocation()).clamp(0.0, 1.0);
        let model_income_bonus = self.model_income_bonus();
        let has_sre = self.staff_count(StaffKind::SiteReliabilityEngineer) > 0;
        let maintenance_crews = self.staff_count(StaffKind::MaintenanceCrew);
        let security_team = self.staff_count(StaffKind::SecurityOps);
        let predictive_failure_ai = self.tech_is_unlocked(TechKind::PredictiveFailureAi);
        let dynamic_load_balancing = self.tech_is_unlocked(TechKind::DynamicLoadBalancing);
        let carbon_capture = self.tech_is_unlocked(TechKind::CarbonCaptureCredits);
        let dominant_regions = self.regional_dominance();
        let regional_cooling_bonus = RegionId::ALL.map(|region| {
            (
                region,
                self.regional_staff_perk_strength(StaffPerk::LiquidCoolingGuru, region) * 0.18,
            )
        });
        let mut event_rng = self.event_rng_state;
        self.day_time_seconds = (self.day_time_seconds + delta_seconds) % DAY_CYCLE_SECONDS;
        self.boosts.tick(delta_seconds);
        self.bailout_cooldown_seconds = (self.bailout_cooldown_seconds - delta_seconds).max(0.0);

        if self.global_blackout_seconds > 0.0 {
            self.global_blackout_seconds = (self.global_blackout_seconds - delta_seconds).max(0.0);
            if self.global_blackout_seconds == 0.0 {
                self.outages_survived = self.outages_survived.saturating_add(1);
                events.push(SimulationEvent::GlobalBlackoutEnded);
            }
        } else {
            self.blackout_check_seconds += delta_seconds;
            if self.blackout_check_seconds >= 300.0 {
                self.blackout_check_seconds %= 300.0;
                if random_unit(&mut event_rng) < 0.16 {
                    self.global_blackout_seconds = 18.0;
                    for node in &mut self.nodes {
                        if node.owned && node.ups_remaining_seconds <= 0.0 {
                            node.ups_remaining_seconds = f32::from(node.backup_banks) * 120.0;
                        }
                    }
                    events.push(SimulationEvent::GlobalBlackout(
                        self.global_blackout_seconds,
                    ));
                }
            }
        }

        if self.solar_storm_seconds > 0.0 {
            self.solar_storm_seconds = (self.solar_storm_seconds - delta_seconds).max(0.0);
            if self.solar_storm_seconds == 0.0 {
                self.storms_survived = self.storms_survived.saturating_add(1);
            }
        } else {
            self.solar_storm_check_seconds += delta_seconds;
            if self.solar_storm_check_seconds >= 340.0 {
                self.solar_storm_check_seconds %= 340.0;
                if random_unit(&mut event_rng) < 0.14 {
                    self.solar_storm_seconds = 25.0;
                    let broken_idx = if self.subsea_cables.is_empty() {
                        None
                    } else {
                        let idx = (random_unit(&mut event_rng) * self.subsea_cables.len() as f32)
                            .floor() as usize;
                        let idx = idx.min(self.subsea_cables.len() - 1);
                        self.subsea_cables[idx].broken_seconds = 25.0;
                        Some(idx)
                    };
                    events.push(SimulationEvent::SolarStormFiberCut(broken_idx));
                }
            }
        }
        for cable in &mut self.subsea_cables {
            if cable.broken_seconds > 0.0 {
                cable.broken_seconds = (cable.broken_seconds - delta_seconds).max(0.0);
            }
        }

        self.macro_cycle_seconds -= delta_seconds;
        if self.macro_cycle_seconds <= 0.0 {
            self.macro_cycle_seconds = 160.0 + random_unit(&mut event_rng) * 80.0;
            let roll = random_unit(&mut event_rng);
            let next_cycle = if roll < 0.34 {
                MacroCycle::AiHypeBoom
            } else if roll < 0.62 {
                MacroCycle::AiWinter
            } else {
                MacroCycle::Normal
            };
            if next_cycle != self.macro_cycle {
                self.macro_cycle = next_cycle;
                events.push(SimulationEvent::MacroCycleChanged(next_cycle));
            }
        }

        let mut total_api_income = 0.0;
        let mut total_storage_income = 0.0;
        let mut total_green_rebates = 0.0;
        let mut total_grid_power_cost = 0.0;
        let mut total_carbon_tax = 0.0;
        let mut total_power_kw = 0.0_f32;
        let mut total_temp_c = 0.0_f32;
        let mut owned_hub_count = 0_u32;
        let income_boost = if self.boosts.income_2x_remaining_secs > 0.0 {
            2.0
        } else {
            1.0
        } * self.balance_pack.income_multiplier;
        let zero_heat = self.boosts.zero_heat_remaining_secs > 0.0;
        let world_time = self.market.elapsed_seconds as f32;
        for node in &mut self.nodes {
            if !node.owned {
                continue;
            }
            owned_hub_count += 1;

            let spec = node.id.spec();
            node.weather_remaining_seconds =
                (node.weather_remaining_seconds - delta_seconds).max(0.0);
            if node.weather_remaining_seconds == 0.0 {
                node.weather_delta_c = 0.0;
            }
            node.weather_check_seconds += delta_seconds;
            if node.weather_check_seconds >= 360.0 {
                node.weather_check_seconds %= 360.0;
                if node.weather_remaining_seconds == 0.0 && random_unit(&mut event_rng) < 0.18 {
                    node.weather_delta_c = 7.0 + random_unit(&mut event_rng) * 8.0;
                    node.weather_remaining_seconds = 90.0 + random_unit(&mut event_rng) * 90.0;
                    events.push(SimulationEvent::WeatherEvent(
                        node.id,
                        node.weather_delta_c,
                        node.weather_remaining_seconds,
                    ));
                }
            }
            let seasonal_cooling = if self.seasonal_winter_enabled {
                0.85
            } else {
                1.0
            };
            let ambient_temperature = (spec.ambient_c
                + 3.0 * solar_phase(spec.longitude, world_time).cos()
                + node.weather_delta_c)
                * seasonal_cooling;
            let sunlight = solar_irradiance(spec.longitude, world_time, node.weather_delta_c);
            let rack_count = node.racks as f32;
            let overclock = node.overclock.compute_multiplier();
            let rack_power = rack_power_kw(node);
            let cooling_power_kw =
                node.cooling_units as f32 * cooling_power_kw_per_unit(node.cooling_tier);
            let power_demand_kw = rack_power + cooling_power_kw;
            let renewable_kw = renewable_output_kw(node, sunlight);
            let psu_capacity_kw = node.psu_tier.clamp(1, 10) as f32 * 120.0;
            let supply_capacity_kw = psu_capacity_kw + renewable_kw;

            node.incentive_remaining_seconds =
                (node.incentive_remaining_seconds - delta_seconds).max(0.0);
            if node.grid_outage_remaining_seconds > 0.0 {
                node.grid_outage_remaining_seconds =
                    (node.grid_outage_remaining_seconds - delta_seconds).max(0.0);
                if node.grid_outage_remaining_seconds == 0.0 {
                    events.push(SimulationEvent::GridRestored(node.id));
                }
                node.ups_remaining_seconds = (node.ups_remaining_seconds - delta_seconds).max(0.0);
            } else {
                node.grid_outage_check_seconds += delta_seconds;
                while node.grid_outage_check_seconds >= 240.0 {
                    node.grid_outage_check_seconds -= 240.0;
                    let redundancy = node.redundancy_tier.saturating_sub(1) as f32;
                    if random_unit(&mut event_rng) < 0.035 / (1.0 + redundancy * 0.55) {
                        node.grid_outage_remaining_seconds =
                            20.0 + random_unit(&mut event_rng) * 40.0;
                        node.ups_remaining_seconds = node.backup_banks as f32 * 120.0;
                        events.push(SimulationEvent::GridOutage(node.id));
                    }
                }
            }

            node.ddos_remaining_seconds = (node.ddos_remaining_seconds - delta_seconds).max(0.0);
            node.ddos_check_seconds += delta_seconds;
            while node.ddos_check_seconds >= 180.0 {
                node.ddos_check_seconds -= 180.0;
                let firewall_protection = 1.0 + node.security_tier as f32 * 0.8;
                let security_bonus = 1.0 + security_team as f32 * 0.6;
                if random_unit(&mut event_rng) < 0.04 / (firewall_protection * security_bonus) {
                    node.ddos_remaining_seconds = 12.0;
                    events.push(SimulationEvent::NetworkAttack(node.id));
                }
            }

            let grid_available =
                node.grid_outage_remaining_seconds <= 0.0 && self.global_blackout_seconds <= 0.0;
            let backup_available = !grid_available && node.ups_remaining_seconds > 0.0;
            if self.global_blackout_seconds > 0.0 && node.ups_remaining_seconds > 0.0 {
                node.ups_remaining_seconds = (node.ups_remaining_seconds - delta_seconds).max(0.0);
            }
            let renewable_covers_demand = renewable_kw >= power_demand_kw;
            let power_available = grid_available || backup_available || renewable_covers_demand;
            if !node.power_tripped && power_demand_kw > supply_capacity_kw * 1.15 {
                node.power_tripped = true;
                events.push(SimulationEvent::PowerBreakerTrip(node.id));
            } else if node.power_tripped && power_demand_kw < supply_capacity_kw * 0.90 {
                node.power_tripped = false;
            }

            let brownout_factor = if power_demand_kw > supply_capacity_kw {
                (supply_capacity_kw / power_demand_kw).clamp(0.45, 1.0)
            } else {
                1.0
            };
            let ddos_factor = if node.ddos_remaining_seconds > 0.0 {
                (0.55 + node.security_tier as f32 * 0.075).min(0.95)
            } else {
                1.0
            };
            let ambient_cooling_bonus =
                (1.0 + (22.0 - ambient_temperature) * 0.018).clamp(0.65, 1.45);
            let local_cooling_bonus = regional_cooling_bonus
                .iter()
                .find(|(region, _)| *region == node.id)
                .map_or(0.0, |(_, bonus)| *bonus);
            let cooling_capacity = node.cooling_units as f32
                * node.cooling_tier.capacity_kw()
                * ambient_cooling_bonus
                * cooling_bonus
                * (1.0 + local_cooling_bonus)
                * redundancy_cooling_factor(node.redundancy_tier);
            let heat_kw = if zero_heat {
                0.0
            } else if power_available && !node.power_tripped {
                rack_heat_kw(node)
                    * (1.0 + node.asic_fabrication_tier as f32 * 0.08)
                    * brownout_factor
            } else {
                0.0
            };
            let thermal_imbalance = heat_kw - cooling_capacity;
            node.predictive_warning_cooldown =
                (node.predictive_warning_cooldown - delta_seconds).max(0.0);
            if predictive_failure_ai
                && node.predictive_warning_cooldown == 0.0
                && thermal_imbalance > 0.0
            {
                let heating_rate = thermal_imbalance * 0.018 / rack_count.max(1.0).sqrt();
                let seconds_to_trip = (100.0 - node.temperature_c) / heating_rate.max(0.001);
                if (0.0..=30.0).contains(&seconds_to_trip) {
                    node.predictive_warning_cooldown = 30.0;
                    events.push(SimulationEvent::PredictiveFailure(node.id, seconds_to_trip));
                }
            }
            node.temperature_c = (node.temperature_c
                + thermal_imbalance * delta_seconds * 0.018 / rack_count.max(1.0).sqrt())
            .clamp(spec.ambient_c + 8.0, 140.0);
            if node.auto_overclock_governor {
                if node.temperature_c >= 84.0 && node.overclock != OverclockProfile::Eco {
                    if node.governor_target_overclock.is_none() {
                        node.governor_target_overclock = Some(node.overclock);
                    }
                    node.overclock = OverclockProfile::Eco;
                    events.push(SimulationEvent::GovernorThrottled(node.id));
                } else if node.temperature_c <= 70.0 {
                    if let Some(target) = node.governor_target_overclock.take() {
                        node.overclock = target;
                        events.push(SimulationEvent::GovernorRestored(node.id));
                    }
                }
            }
            if node.racks > 0
                && node.overclock == OverclockProfile::Overdrive
                && random_unit(&mut event_rng) < delta_seconds * 0.0005
            {
                node.temperature_c = (node.temperature_c + 8.0).min(140.0);
                node.wear = (node.wear + 0.02).min(1.0);
                events.push(SimulationEvent::OverclockThermalSpike(node.id));
            }

            if node.temperature_c > 70.0
                && node.racks > 0
                && node.overclock != OverclockProfile::Cryogenic
            {
                node.wear = (node.wear
                    + (node.temperature_c - 70.0)
                        * delta_seconds
                        * (0.000002 + (overclock - 1.0).max(0.0) * 0.000012))
                    .clamp(0.0, 1.0);
            } else if maintenance_crews > 0 {
                node.wear =
                    (node.wear - delta_seconds * maintenance_crews as f32 * 0.0008).max(0.0);
            }

            let was_operational = node.operational;
            let recovery_threshold = if has_sre { 95.0 } else { 85.0 };
            let thermal_safe = if was_operational {
                node.temperature_c < 100.0
            } else {
                node.temperature_c < recovery_threshold
            };
            node.operational = thermal_safe && power_available && !node.power_tripped;
            if was_operational && !node.operational && node.temperature_c >= 100.0 {
                events.push(SimulationEvent::NodeOverheated(node.id));
            } else if !was_operational && node.operational {
                events.push(SimulationEvent::NodeRecovered(node.id));
            }
            let throttle = if node.temperature_c <= 85.0 {
                1.0
            } else {
                (1.0 - (node.temperature_c - 85.0) / 15.0).clamp(0.0, 1.0)
            };
            let physical_compute = if node.operational {
                rack_compute_tflops(node)
                    * overclock
                    * throttle
                    * (1.0 - node.wear * 0.45)
                    * brownout_factor
                    * ddos_factor
                    * compute_multiplier
            } else {
                0.0
            };
            let shared_compute_factor = overclock
                * throttle
                * (1.0 - node.wear * 0.45)
                * brownout_factor
                * ddos_factor
                * compute_multiplier;
            let specialization_compute = if node.operational {
                rack_compute_by_specialization(node, specialization_compute_factor)
                    * shared_compute_factor
                    * load_balance_factor(dynamic_load_balancing, node.temperature_c)
            } else {
                0.0
            };
            let training_compute = if node.operational {
                rack_compute_by_specialization(node, |specialization| {
                    if specialization == RackSpecialization::Training {
                        1.35
                    } else {
                        0.7
                    }
                }) * shared_compute_factor
                    * (1.0 + node.interconnect_tier.saturating_sub(1) as f32 * 0.08)
            } else {
                0.0
            };
            let power_kw = if node.operational {
                power_demand_kw
            } else {
                cooling_power_kw
            };
            any_compute_online |= physical_compute > 0.0;
            cluster_compute_tflops += specialization_compute;
            training_compute_tflops += training_compute;
            let billable_compute =
                specialization_compute * (1.0 - training_allocation) * (1.0 + model_income_bonus);
            let gross_income = billable_compute as f64 * 0.02 * income_boost;
            let dominance_bonus = if dominant_regions.contains(&node.id) {
                1.15
            } else {
                1.0
            };
            let storage_income =
                f64::from(rack_specialization_count(node, RackSpecialization::Storage))
                    * 0.3
                    * income_boost;
            let spot_mult = spot_price_multiplier(self.day_time_seconds, spec.longitude);
            let energy_rate = spec.electricity_rate
                * spot_mult as f32
                * if node.incentive_remaining_seconds > 0.0 {
                    0.7
                } else {
                    1.0
                };
            let grid_import_kw = if grid_available {
                (power_kw - renewable_kw).max(0.0)
            } else {
                0.0
            };
            let upkeep = f64::from(node.backup_banks) * 0.015
                + f64::from(node.solar_arrays + node.wind_turbines) * 0.008
                + f64::from(node.smr_units) * 0.12;
            let scenario_power_mult = if self.scenario.active == Some(ScenarioKind::GreenOnlyEmpire)
            {
                3.0
            } else {
                1.0
            };
            let grid_power_cost = (grid_import_kw * energy_rate * 0.02 * power_cost_multiplier)
                as f64
                * scenario_power_mult;
            let carbon_tax = f64::from(grid_import_kw) * 0.004;
            let operating_cost = grid_power_cost + carbon_tax + upkeep;
            let green_rebate = f64::from(renewable_kw) * 0.003
                + if carbon_capture {
                    f64::from((renewable_kw - power_demand_kw).max(0.0)) * 0.003
                } else {
                    0.0
                };
            total_api_income += gross_income * dominance_bonus;
            total_storage_income += storage_income;
            total_green_rebates += green_rebate;
            total_grid_power_cost += grid_power_cost + upkeep;
            total_carbon_tax += carbon_tax;
            total_power_kw += power_kw;
            total_temp_c += node.temperature_c;
            net_income +=
                gross_income * dominance_bonus + storage_income + green_rebate - operating_cost;
        }
        let payroll_cost = f64::from(maintenance_crews) * 0.35 + self.staff_payroll_per_second();
        net_income -= payroll_cost;
        let cfo_mult =
            1.0 + f64::from(self.executive_bonus(ExecutiveRole::ChiefFinancialOfficer)) * 0.08;
        net_income *= cfo_mult;
        let patent_royalties = f64::from(self.research.patents_filed)
            * self.rivals.len() as f64
            * if self.tech_is_unlocked(TechKind::PatentLicensing) {
                0.05
            } else {
                0.0
            };
        net_income += patent_royalties;
        let loan_interest = self.loans.interest_per_second();
        if loan_interest > 0.0 {
            let paid = (loan_interest * delta_seconds as f64).min(self.credits);
            self.loans.total_interest_paid += paid;
            net_income -= loan_interest;
        }
        self.event_rng_state = event_rng;

        if any_compute_online {
            self.training_seconds += delta_seconds;
        }
        let leased_compute = self.tick_market(delta_seconds, cluster_compute_tflops, &mut events);
        cluster_compute_tflops += leased_compute;
        training_compute_tflops += leased_compute;
        let community_talent = self.model_lab.community_talent;
        let training_speed = self.algorithmic_training_multiplier();
        let model_events = self.model_lab.tick(
            delta_seconds,
            training_compute_tflops,
            community_talent,
            training_speed,
            self.tech_is_unlocked(TechKind::AutomatedDataScrubbing),
        );
        for event in model_events {
            match event {
                ModelEvent::Completed(id) => {
                    events.push(SimulationEvent::FrontierModelCompleted(id))
                }
                ModelEvent::Diverged(id) => events.push(SimulationEvent::TrainingDiverged(id)),
                ModelEvent::Checkpoint => {}
                ModelEvent::Breakthrough(id) => events.push(SimulationEvent::ModelBreakthrough(id)),
                ModelEvent::PrDisaster(id, fine) => {
                    self.credits = (self.credits - fine).max(0.0);
                    self.reputation = self.reputation.saturating_sub(20);
                    events.push(SimulationEvent::ModelPrDisaster(id, fine));
                }
            }
        }
        let api_income = self.model_lab.api_revenue_per_second(
            f64::from(cluster_compute_tflops)
                * 1_000.0
                * f64::from(1.0 - training_allocation)
                * self.inference_income_multiplier()
                * f64::from(self.market_demand_multiplier())
                * self.macro_cycle.demand_multiplier(),
        ) * f64::from(self.market.api_price / 20.0)
            * income_boost;
        let special_income = (self.orbital_dc.income_per_second()
            + self.undersea_dc.income_per_second())
            * income_boost;
        let special_tflops = self.orbital_dc.tflops() + self.undersea_dc.tflops();
        cluster_compute_tflops += special_tflops;
        let total_net_per_sec = net_income + api_income + special_income;
        let contract_rate = self.active_contract.as_ref().map_or(0.0, |c| {
            c.credits_reward / f64::from(c.required_seconds.max(1.0))
        });
        self.last_profit_breakdown = ProfitBreakdown {
            api_income: total_api_income * cfo_mult + api_income + total_storage_income * cfo_mult,
            contract_income: contract_rate,
            royalty_income: patent_royalties,
            green_rebates: total_green_rebates * cfo_mult,
            grid_power_cost: total_grid_power_cost * cfo_mult,
            carbon_tax: total_carbon_tax * cfo_mult,
            payroll_cost: payroll_cost * cfo_mult,
            loan_interest,
            net_per_sec: total_net_per_sec,
        };
        self.credits = (self.credits + total_net_per_sec * delta_seconds as f64).max(0.0);
        if self.sandbox_mode {
            self.credits = self.credits.max(1_000_000_000.0);
        } else if self.credits <= 1.0
            && total_net_per_sec <= 0.0
            && self.bailout_cooldown_seconds <= 0.0
        {
            let bailout = 750.0;
            self.credits += bailout;
            self.bailout_cooldown_seconds = 45.0;
            events.push(SimulationEvent::EmergencyBailout(bailout));
        }
        let avg_temp_c = if owned_hub_count > 0 {
            total_temp_c / owned_hub_count as f32
        } else {
            22.0
        };
        let valuation = self.valuation();
        let tps = self.tokens_per_second();
        self.analytics.record(
            delta_seconds,
            AnalyticsSample {
                cash: self.credits,
                net_per_sec: total_net_per_sec,
                valuation,
                tps,
                power_kw: total_power_kw,
                avg_temp_c,
            },
        );
        self.tick_contract(delta_seconds, &mut events);
        self.tick_consortium(delta_seconds, cluster_compute_tflops, &mut events);
        self.tick_staff(delta_seconds, &mut events);
        self.update_trophies(&mut events);
        self.tick_training(delta_seconds, &mut events);
        self.tick_research(
            delta_seconds,
            cluster_compute_tflops,
            any_compute_online,
            &mut events,
        );
        self.check_achievements(&mut events);
        self.tick_section8(delta_seconds, valuation, &mut events);
        events
    }

    fn tick_market(
        &mut self,
        delta_seconds: f32,
        player_compute_tflops: f32,
        events: &mut Vec<SimulationEvent>,
    ) -> f32 {
        self.market.elapsed_seconds += f64::from(delta_seconds);
        for headline in &mut self.market.headlines {
            headline.seconds_ago += delta_seconds;
        }
        self.market.outage_demand_remaining_seconds =
            (self.market.outage_demand_remaining_seconds - delta_seconds).max(0.0);
        self.market.gpu_shortage_remaining_seconds =
            (self.market.gpu_shortage_remaining_seconds - delta_seconds).max(0.0);
        self.market.pr_campaign_remaining_seconds =
            (self.market.pr_campaign_remaining_seconds - delta_seconds).max(0.0);
        if self.market.pr_campaign_remaining_seconds == 0.0 {
            self.market.pr_demand_bonus = 0.0;
        }
        self.market.buyback_remaining_seconds =
            (self.market.buyback_remaining_seconds - delta_seconds).max(0.0);
        if self.market.buyback_remaining_seconds == 0.0 {
            self.market.buyback_compute_bonus = 0.0;
        }

        let difficulty = self.market.difficulty;
        let difficulty_multiplier = difficulty.growth_multiplier();
        let player_open_source = self
            .model_lab
            .models
            .iter()
            .any(|model| model.open_source && !model.archived);
        let mut rng = self.event_rng_state;
        let mut expanded = Vec::new();
        let mut releases = Vec::new();
        let mut outage_announcements = Vec::new();
        let mut data_center_locations = self.all_data_center_locations();

        for rival in &mut self.rivals {
            if !rival.active {
                continue;
            }
            rival.valuation *=
                (rival.growth_per_second * difficulty_multiplier * f64::from(delta_seconds)).exp();
            rival.cash += rival.revenue_per_second * f64::from(delta_seconds);
            rival.outage_remaining_seconds =
                (rival.outage_remaining_seconds - delta_seconds).max(0.0);
            if rival.outage_remaining_seconds == 0.0 {
                for hub in &mut rival.hubs {
                    hub.operational = true;
                }
            }

            rival.next_expansion_seconds -= delta_seconds * difficulty_multiplier as f32;
            if rival.next_expansion_seconds <= 0.0
                && rival.cash >= 5_000.0
                && rival.hubs.len() < MAX_DATA_CENTERS_PER_CORP
            {
                if let Some((latitude, longitude)) =
                    sample_land_site(&mut rng, &data_center_locations)
                {
                    let region = nearest_region(latitude, longitude);
                    let racks = 1 + (random_unit(&mut rng) * 3.0) as u32;
                    rival.cash -= 5_000.0;
                    rival.valuation += 7_500.0;
                    rival.hubs.push(RivalHub {
                        region,
                        racks,
                        level: 1,
                        compute_tflops: racks as f32
                            * BASE_TFLOPS_PER_RACK
                            * (1.0 + difficulty_multiplier as f32 * 0.1),
                        operational: true,
                        latitude: Some(latitude),
                        longitude: Some(longitude),
                    });
                    data_center_locations.push((latitude, longitude));
                    expanded.push((rival.name.clone(), region));
                }
                rival.next_expansion_seconds =
                    (150.0 + random_unit(&mut rng) * 120.0) / difficulty_multiplier as f32;
            }

            rival.next_release_seconds -= delta_seconds * difficulty_multiplier as f32;
            if rival.next_release_seconds <= 0.0 {
                let previous_elo = rival
                    .models
                    .iter()
                    .map(|model| model.elo)
                    .max()
                    .unwrap_or(800);
                let improvement = 12 + (random_unit(&mut rng) * 31.0) as u16;
                let elo = previous_elo.saturating_add(improvement).min(2_400);
                rival.release_count = rival.release_count.saturating_add(1);
                let model_name = match rival.strategy {
                    RivalStrategy::Aggressive => "Turbo",
                    RivalStrategy::Eco => "Green",
                    RivalStrategy::OpenSource => "Community",
                    RivalStrategy::SafetyFirst => "Aligned",
                    RivalStrategy::Enterprise => "Enterprise",
                };
                let model = RivalModel {
                    name: format!("{} {model_name}", rival.name),
                    version: format!("v{}.0", rival.release_count + 1),
                    elo,
                    open_source: rival.strategy == RivalStrategy::OpenSource,
                };
                rival.models.push(model.clone());
                if rival.models.len() > 8 {
                    rival.models.remove(0);
                }
                rival.talent = rival.talent.saturating_add(1);
                releases.push((rival.name.clone(), model.name.clone(), elo));
                rival.next_release_seconds =
                    (210.0 + random_unit(&mut rng) * 180.0) / difficulty_multiplier as f32;
            }

            rival.outage_check_seconds += delta_seconds;
            while rival.outage_check_seconds >= 240.0 {
                rival.outage_check_seconds -= 240.0;
                let outage_chance = 0.012 * difficulty_multiplier as f32;
                if random_unit(&mut rng) < outage_chance {
                    rival.outage_remaining_seconds = 30.0 + random_unit(&mut rng) * 30.0;
                    for hub in &mut rival.hubs {
                        hub.operational = false;
                    }
                    outage_announcements.push(rival.name.clone());
                }
            }

            let total_capacity = rival
                .hubs
                .iter()
                .filter(|hub| hub.operational)
                .map(|hub| hub.compute_tflops)
                .sum::<f32>();
            let best_elo = rival
                .models
                .iter()
                .map(|model| model.elo)
                .max()
                .unwrap_or(800);
            let price_factor = (20.0 / rival.api_price.max(1.0)).sqrt().clamp(0.45, 1.8);
            rival.revenue_per_second = f64::from(total_capacity)
                * 0.015
                * f64::from(price_factor)
                * (1.0 + f64::from(best_elo) / 4_000.0)
                * if rival.outage_remaining_seconds > 0.0 {
                    0.1
                } else {
                    1.0
                };
        }
        self.event_rng_state = rng;

        for (name, region) in expanded {
            self.add_market_headline(
                format!("{name} opens a new compute hub in {}.", region.spec().name),
                [34, 211, 238],
            );
            events.push(SimulationEvent::RivalExpanded(name, region));
        }
        for (name, model, elo) in releases {
            self.add_market_headline(
                format!("{name} releases {model} · ELO {elo}."),
                [167, 139, 250],
            );
            events.push(SimulationEvent::RivalModelReleased(name, model, elo));
        }
        for name in outage_announcements {
            self.market.outage_demand_remaining_seconds =
                self.market.outage_demand_remaining_seconds.max(45.0);
            self.add_market_headline(
                format!("{name} suffers a regional outage. API demand surges 3×."),
                [239, 68, 68],
            );
            events.push(SimulationEvent::RivalOutage(name));
        }

        self.market.price_war_timer += delta_seconds;
        if self.market.price_war_timer >= 30.0 {
            self.market.price_war_timer %= 30.0;
            let player_price = self.market.api_price;
            let mut price_news = Vec::new();
            for rival in &mut self.rivals {
                if !rival.active {
                    continue;
                }
                let previous = rival.api_price;
                rival.api_price = match rival.strategy {
                    RivalStrategy::Aggressive => (rival.api_price
                        * if player_open_source { 0.86 } else { 0.92 })
                    .max(player_price * 0.72)
                    .max(2.0),
                    RivalStrategy::Eco | RivalStrategy::SafetyFirst => {
                        (rival.api_price * 1.005).min(80.0)
                    }
                    RivalStrategy::OpenSource => (rival.api_price * 0.99).max(3.0),
                    RivalStrategy::Enterprise => (rival.api_price * 1.002).min(90.0),
                };
                if (previous - rival.api_price).abs() >= 1.0 {
                    price_news.push((rival.name.clone(), rival.api_price));
                }
            }
            for (name, price) in price_news {
                self.add_market_headline(
                    format!("{name} revises API pricing to ${price:.0}/M tokens."),
                    [251, 191, 36],
                );
            }
        }

        self.market.gpu_shortage_check_seconds += delta_seconds;
        while self.market.gpu_shortage_check_seconds >= 480.0 {
            self.market.gpu_shortage_check_seconds -= 480.0;
            if random_unit(&mut self.event_rng_state) < 0.035 / difficulty_multiplier as f32 {
                self.market.gpu_shortage_remaining_seconds = 120.0;
                self.market.chip_auction_remaining_seconds = 90.0;
                self.market.chip_auction_rival = None;
                self.add_market_headline(
                    "Global GPU shortage doubles spot rack prices. Chip shipment auction open."
                        .to_owned(),
                    [245, 158, 11],
                );
                events.push(SimulationEvent::GpuShortage);
            }
        }
        self.market.chip_auction_remaining_seconds =
            (self.market.chip_auction_remaining_seconds - delta_seconds).max(0.0);
        if self.market.chip_auction_remaining_seconds > 0.0
            && self.market.chip_auction_remaining_seconds <= 45.0
            && self.market.chip_auction_rival.is_none()
        {
            if let Some((rival_index, rival)) = self
                .rivals
                .iter_mut()
                .enumerate()
                .filter(|(_, rival)| rival.active && rival.cash >= 15_000.0)
                .max_by_key(|(_, rival)| {
                    rival
                        .models
                        .iter()
                        .map(|model| model.elo)
                        .max()
                        .unwrap_or(800)
                })
            {
                rival.cash -= 15_000.0;
                rival.valuation += 22_500.0;
                if let Some(hub) = rival.hubs.iter_mut().find(|hub| hub.operational) {
                    hub.racks = hub.racks.saturating_add(1);
                    hub.level = hub.level.saturating_add(1).min(10);
                    hub.compute_tflops += BASE_TFLOPS_PER_RACK;
                }
                self.market.chip_auction_rival = Some(rival_index);
                let name = rival.name.clone();
                self.add_market_headline(
                    format!("{name} secures a next-generation GPU shipment."),
                    [251, 191, 36],
                );
                events.push(SimulationEvent::RivalWonChipAuction(name));
            }
        }

        if let Some(alliance) = &mut self.market.alliance {
            alliance.remaining_seconds -= delta_seconds;
            if alliance.remaining_seconds <= 0.0 {
                self.market.alliance = None;
                self.add_market_headline(
                    "Temporary compute-sharing alliance has ended.".to_owned(),
                    [148, 163, 184],
                );
            }
        }
        if let Some(venture) = &mut self.market.joint_venture {
            venture.remaining_seconds -= delta_seconds;
            if venture.remaining_seconds <= 0.0 {
                let partner = self
                    .rivals
                    .get(venture.rival_index)
                    .map(|rival| rival.name.clone())
                    .unwrap_or_else(|| "Consortium partner".to_owned());
                if let Some(rival) = self.rivals.get_mut(venture.rival_index) {
                    rival.valuation += 50_000.0;
                    rival.cash += 25_000.0;
                }
                self.credits += 50_000.0;
                self.reputation = self.reputation.saturating_add(25);
                self.market.joint_venture = None;
                self.add_market_headline(
                    format!("Joint research venture with {partner} delivered mutual rewards."),
                    [74, 222, 128],
                );
                events.push(SimulationEvent::JointVentureCompleted(partner));
            }
        }

        self.market.poach_check_seconds += delta_seconds;
        if self.market.pending_poach.is_some() {
            let expired = self.market.pending_poach.as_mut().is_some_and(|offer| {
                offer.remaining_seconds -= delta_seconds;
                offer.remaining_seconds <= 0.0
            });
            if expired {
                if let Some(offer) = self.market.pending_poach.take() {
                    let lost = self.remove_one_staff(offer.staff);
                    if lost {
                        let name = self
                            .rivals
                            .get(offer.rival_index)
                            .map(|rival| rival.name.clone())
                            .unwrap_or_else(|| "A rival".to_owned());
                        self.add_market_headline(
                            format!("{name} poaches your {}.", offer.staff.name()),
                            [239, 68, 68],
                        );
                    }
                }
            }
        } else if self.market.poach_check_seconds >= 240.0 && !self.staff.is_empty() {
            self.market.poach_check_seconds = 0.0;
            if random_unit(&mut self.event_rng_state) < 0.008 * difficulty_multiplier as f32 {
                let staff_index = ((random_unit(&mut self.event_rng_state)
                    * self.staff.len() as f32) as usize)
                    .min(self.staff.len() - 1);
                let staff = self.staff[staff_index].0;
                let rival_index = ((random_unit(&mut self.event_rng_state)
                    * self.rivals.len() as f32) as usize)
                    .min(self.rivals.len().saturating_sub(1));
                if self
                    .rivals
                    .get(rival_index)
                    .is_some_and(|rival| rival.active)
                {
                    self.market.pending_poach = Some(TalentOffer {
                        rival_index,
                        staff,
                        salary_offer: staff.base_cost() * 1.6,
                        remaining_seconds: 45.0,
                    });
                    events.push(SimulationEvent::TalentPoaching);
                }
            }
        }

        let latency = self.latency_ms();
        let uptime = self.uptime_percent();
        let mut completed_auction = Vec::new();
        for (index, contract) in self.market.market_contracts.iter_mut().enumerate() {
            contract.remaining_seconds -= delta_seconds;
            if contract.bidder == Some(usize::MAX) {
                if player_compute_tflops >= contract.compute_required
                    && latency <= contract.max_latency_ms
                    && uptime >= 90.0
                {
                    contract.progress_seconds += delta_seconds;
                }
            } else if contract.bidder.is_none() && contract.remaining_seconds < 150.0 {
                if let Some((rival_index, _)) = self
                    .rivals
                    .iter()
                    .enumerate()
                    .filter(|(_, rival)| rival.active)
                    .max_by_key(|(_, rival)| {
                        rival
                            .models
                            .iter()
                            .map(|model| model.elo)
                            .max()
                            .unwrap_or(800)
                    })
                {
                    contract.bidder = Some(rival_index);
                }
            }
            if contract.bidder == Some(usize::MAX) && contract.progress_seconds >= 30.0 {
                completed_auction.push((index, contract.payout, None));
            } else if contract.remaining_seconds <= 0.0 {
                completed_auction.push((
                    index,
                    0.0,
                    contract.bidder.filter(|bidder| *bidder != usize::MAX),
                ));
            }
        }
        completed_auction.sort_by_key(|(index, _, _)| std::cmp::Reverse(*index));
        for (index, reward, rival_winner) in completed_auction {
            if index >= self.market.market_contracts.len() {
                continue;
            }
            let contract = self.market.market_contracts.remove(index);
            if reward > 0.0 {
                self.credits += reward;
                self.reputation = self.reputation.saturating_add(30);
                self.add_market_headline(
                    format!(
                        "Enterprise auction won: {} · +${reward:.0}.",
                        contract.title
                    ),
                    [74, 222, 128],
                );
            } else if contract.bidder == Some(usize::MAX) {
                self.reputation = self.reputation.saturating_sub(10);
                self.add_market_headline(
                    format!("SLA failure: {} contract bid forfeited.", contract.title),
                    [239, 68, 68],
                );
                events.push(SimulationEvent::MarketAuctionFailed(contract.title));
            } else if let Some(rival_index) = rival_winner {
                if let Some(rival) = self.rivals.get_mut(rival_index) {
                    rival.cash += contract.payout * 0.85;
                    rival.valuation += contract.payout * 1.2;
                    let name = rival.name.clone();
                    self.add_market_headline(
                        format!(
                            "{name} wins {} · +${:.0} contract revenue.",
                            contract.title, contract.payout
                        ),
                        [251, 191, 36],
                    );
                    events.push(SimulationEvent::RivalWonMarketContract(
                        name,
                        contract.title,
                    ));
                }
            }
            if self.market.market_contracts.is_empty() {
                self.market.market_contracts = initial_contract_auctions();
            }
        }
        for investment in &self.market.investments {
            if let Some(rival) = self.rivals.get(investment.rival_index) {
                self.credits += investment.amount
                    * rival.growth_per_second
                    * difficulty_multiplier
                    * f64::from(delta_seconds)
                    * 0.15;
            }
        }

        let market_share = self.market_share_percent();
        if market_share > 60.0 {
            self.market.antitrust_timer += delta_seconds;
            if self.market.antitrust_timer >= 180.0 {
                self.market.antitrust_timer = 0.0;
                let tax = self.valuation() * 0.005;
                self.credits = (self.credits - tax).max(0.0);
                self.add_market_headline(
                    format!("Antitrust scrutiny levies a ${tax:.0} market-dominance tax."),
                    [245, 158, 11],
                );
                events.push(SimulationEvent::AntitrustScrutiny);
            }
        } else {
            self.market.antitrust_timer = 0.0;
        }

        self.market.history_timer += delta_seconds;
        if self.market.history_timer >= 10.0 {
            self.market.history_timer %= 10.0;
            self.market.valuation_history.push(ValuationSnapshot {
                player: self.valuation(),
                rivals: self.rivals.iter().map(|rival| rival.valuation).collect(),
            });
            if self.market.valuation_history.len() > 120 {
                self.market.valuation_history.remove(0);
            }
        }

        if let Some(alliance) = &self.market.alliance {
            self.rivals
                .get(alliance.rival_index)
                .filter(|rival| rival.active)
                .map_or(0.0, |_| alliance.compute_tflops)
        } else {
            0.0
        }
    }

    fn add_market_headline(&mut self, text: String, color: [u8; 3]) {
        self.market.headlines.insert(
            0,
            MarketHeadline {
                seconds_ago: 0.0,
                text,
                color,
            },
        );
        self.market.headlines.truncate(10);
    }

    fn remove_one_staff(&mut self, staff: StaffKind) -> bool {
        let Some(index) = self
            .staff
            .iter()
            .position(|(kind, count)| *kind == staff && *count > 0)
        else {
            return false;
        };
        self.staff[index].1 -= 1;
        if self.staff[index].1 == 0 {
            self.staff.remove(index);
        }
        if let Some(member_index) = self
            .staff_management
            .roster
            .iter()
            .position(|member| member.kind == staff)
        {
            self.staff_management.roster.remove(member_index);
        }
        true
    }

    fn market_demand_multiplier(&self) -> f32 {
        let player_price = self.market.api_price.max(1.0);
        let rival_price = self
            .rivals
            .iter()
            .filter(|rival| rival.active)
            .map(|rival| rival.api_price)
            .fold(f32::INFINITY, f32::min);
        let price_position = if rival_price.is_finite() {
            (rival_price / player_price).clamp(0.65, 1.35)
        } else {
            1.0
        };
        let outage = if self.market.outage_demand_remaining_seconds > 0.0 {
            3.0
        } else {
            1.0
        };
        let pr =
            1.0 + self.market.pr_demand_bonus + self.staff_perk_strength(StaffPerk::PrAce) * 0.2;
        let crown = if self.player_elo()
            >= self
                .rivals
                .iter()
                .filter(|rival| rival.active)
                .flat_map(|rival| rival.models.iter().map(|model| model.elo))
                .max()
                .unwrap_or(0)
        {
            1.4
        } else {
            1.0
        };
        (price_position * outage * pr * crown).clamp(0.35, 4.5)
    }

    fn player_elo(&self) -> u16 {
        self.model_lab
            .models
            .iter()
            .filter(|model| model.status == crate::sim::models::ModelStatus::Ready)
            .map(|model| model.elo)
            .max()
            .unwrap_or(800)
    }

    fn regional_dominance(&self) -> Vec<RegionId> {
        RegionId::ALL
            .into_iter()
            .filter(|region| {
                let player_compute = self
                    .nodes
                    .iter()
                    .find(|node| node.id == *region && node.owned && node.operational)
                    .map_or(0.0, |node| self.node_stats(node.id).compute_tflops);
                player_compute > 0.0
                    && player_compute
                        > self
                            .rivals
                            .iter()
                            .filter(|rival| rival.active)
                            .flat_map(|rival| rival.hubs.iter())
                            .filter(|hub| hub.region == *region && hub.operational)
                            .map(|hub| hub.compute_tflops)
                            .sum::<f32>()
            })
            .collect()
    }

    pub fn set_api_price(&mut self, price: f32) -> Result<()> {
        if !price.is_finite() || !(1.0..=200.0).contains(&price) {
            bail!("API price must be between $1 and $200 per million tokens.");
        }
        self.market.api_price = price;
        Ok(())
    }

    pub fn set_rival_difficulty(&mut self, difficulty: RivalDifficulty) {
        self.market.difficulty = difficulty;
    }

    pub fn bid_market_contract(&mut self, index: usize) -> Result<()> {
        let contract = self
            .market
            .market_contracts
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("That auction is no longer available."))?;
        if contract.bidder.is_some() {
            bail!("That enterprise contract already has a bidder.");
        }
        let available_compute = self
            .nodes
            .iter()
            .filter(|node| node.owned && node.operational)
            .map(|node| self.node_stats(node.id).compute_tflops)
            .sum::<f32>();
        let contract_compute = available_compute * self.model_lab.contract_compute_multiplier();
        if contract_compute < contract.compute_required
            || self.latency_ms() > contract.max_latency_ms
            || self.uptime_percent() < 90.0
        {
            bail!("Your current network does not meet this contract's compute, latency, and uptime requirements.");
        }
        let deposit = contract.payout * 0.1;
        if self.credits < deposit {
            bail!("A ${deposit:.0} bid deposit is required.");
        }
        self.credits -= deposit;
        let contract = &mut self.market.market_contracts[index];
        contract.bidder = Some(usize::MAX);
        contract.bid_amount = deposit;
        contract.progress_seconds = 0.0;
        Ok(())
    }

    pub fn respond_to_poach(&mut self, retain_staff: bool) -> Result<()> {
        let offer = self
            .market
            .pending_poach
            .take()
            .ok_or_else(|| anyhow::anyhow!("There is no active talent offer."))?;
        if retain_staff {
            let cost = offer.salary_offer;
            if self.credits < cost {
                self.market.pending_poach = Some(offer);
                bail!("Matching the offer costs ${cost:.0}.");
            }
            self.credits -= cost;
            self.add_market_headline(
                format!(
                    "You retained your {} with a counter-offer.",
                    offer.staff.name()
                ),
                [74, 222, 128],
            );
        } else if self.remove_one_staff(offer.staff) {
            if let Some(rival) = self.rivals.get_mut(offer.rival_index) {
                rival.talent = rival.talent.saturating_add(1);
            }
        }
        Ok(())
    }

    pub fn counter_poach(&mut self, rival_index: usize) -> Result<()> {
        if self.staff_management.roster.len() >= self.staff_cap() as usize {
            bail!("Expand the HQ office before recruiting more staff.");
        }
        let rival = self
            .rivals
            .get(rival_index)
            .filter(|rival| rival.active)
            .ok_or_else(|| anyhow::anyhow!("That rival is unavailable."))?;
        let cost = 12_000.0 + f64::from(rival.talent) * 2_000.0;
        if self.credits < cost {
            bail!("Counter-poaching costs ${cost:.0}.");
        }
        self.credits -= cost;
        let rival_name = self.rivals[rival_index].name.clone();
        let rival = &mut self.rivals[rival_index];
        rival.talent = rival.talent.saturating_sub(1);
        rival.valuation = (rival.valuation - cost * 2.0).max(1_000.0);
        self.record_staff_hire(StaffKind::ResearchScientist);
        let member_id = self.staff_management.next_member_id;
        self.staff_management.next_member_id = member_id.saturating_add(1);
        self.staff_management.roster.push(StaffMember {
            id: member_id,
            name: format!("Counter-Poached Researcher {member_id}"),
            kind: StaffKind::ResearchScientist,
            perk: perk_for_staff(StaffKind::ResearchScientist),
            rarity: StaffRarity::Senior,
            ..StaffMember::default()
        });
        self.reputation = self.reputation.saturating_add(4);
        self.add_market_headline(
            format!("Elite talent recruited from {rival_name}."),
            [74, 222, 128],
        );
        Ok(())
    }

    pub fn acquire_rival(&mut self, rival_index: usize) -> Result<()> {
        let rival = self
            .rivals
            .get(rival_index)
            .filter(|rival| rival.active)
            .ok_or_else(|| anyhow::anyhow!("That corporation is unavailable."))?;
        if self.valuation() < rival.valuation * 3.0 {
            bail!("Acquisition requires an empire valued at three times the target.");
        }
        let cost = rival.valuation;
        if self.credits < cost {
            bail!("Acquiring {} costs ${cost:.0} in cash.", rival.name);
        }
        let acquired = self.rivals[rival_index].clone();
        self.credits -= cost;
        self.reputation = self.reputation.saturating_add(20);
        self.research.patents_filed = self.research.patents_filed.saturating_add(acquired.patents);
        for hub in &acquired.hubs {
            let node = self.node_mut(hub.region);
            node.owned = true;
            node.level = node.level.max(hub.level).min(10);
            node.racks = node.racks.saturating_add(hub.racks);
            while node.rack_tiers.len() < node.racks as usize {
                node.rack_tiers.push(1);
            }
            while node.rack_specializations.len() < node.racks as usize {
                node.rack_specializations
                    .push(RackSpecialization::Inference);
            }
            node.cooling_units = node.cooling_units.max(hub.racks);
            node.uplinks = node.uplinks.max(1);
        }
        let rival = &mut self.rivals[rival_index];
        rival.active = false;
        rival.acquisitions = rival.acquisitions.saturating_add(1);
        self.add_market_headline(
            format!("{} acquired. Its hubs join your network.", acquired.name),
            [74, 222, 128],
        );
        Ok(())
    }

    pub fn start_compute_alliance(&mut self, rival_index: usize) -> Result<()> {
        if self.market.alliance.is_some() {
            bail!("A compute-sharing alliance is already active.");
        }
        let rival = self
            .rivals
            .get(rival_index)
            .filter(|rival| rival.active)
            .ok_or_else(|| anyhow::anyhow!("That corporation is unavailable."))?;
        let compute_tflops = rival
            .hubs
            .iter()
            .filter(|hub| hub.operational)
            .map(|hub| hub.compute_tflops)
            .sum::<f32>()
            * 0.2;
        if compute_tflops <= 0.0 {
            bail!("That corporation has no compute available to lease.");
        }
        self.market.alliance = Some(ComputeAlliance {
            rival_index,
            compute_tflops,
            remaining_seconds: 120.0,
        });
        Ok(())
    }

    pub fn start_joint_venture(&mut self, rival_index: usize) -> Result<()> {
        if self.market.joint_venture.is_some() {
            bail!("A consortium venture is already in progress.");
        }
        let rival = self
            .rivals
            .get(rival_index)
            .filter(|rival| rival.active)
            .ok_or_else(|| anyhow::anyhow!("That consortium partner is unavailable."))?;
        let cost = 10_000.0;
        if self.credits < cost {
            bail!("Co-funding the venture costs ${cost:.0}.");
        }
        self.credits -= cost;
        self.market.joint_venture = Some(JointVenture {
            rival_index,
            remaining_seconds: 180.0,
        });
        self.add_market_headline(
            format!("Consortium joint venture launched with {}.", rival.name),
            [167, 139, 250],
        );
        Ok(())
    }

    pub fn launch_pr_campaign(&mut self, campaign: PrCampaign) -> Result<()> {
        if self.market.pr_campaign_remaining_seconds > 0.0 {
            bail!("A PR campaign is already active.");
        }
        let cost = campaign.cost();
        if self.credits < cost {
            bail!("{} costs ${cost:.0}.", campaign.name());
        }
        self.credits -= cost;
        self.market.pr_demand_bonus = campaign.demand_bonus();
        self.market.pr_campaign_remaining_seconds = 120.0;
        self.add_market_headline(
            format!(
                "{} launched: demand +{:.0}% for two minutes.",
                campaign.name(),
                campaign.demand_bonus() * 100.0
            ),
            [167, 139, 250],
        );
        Ok(())
    }

    pub fn invest_in_rival(&mut self, rival_index: usize, amount: f64) -> Result<()> {
        if !amount.is_finite() || amount < 1_000.0 {
            bail!("Investment must be at least $1,000.");
        }
        let rival_name = self
            .rivals
            .get(rival_index)
            .filter(|rival| rival.active)
            .map(|rival| rival.name.clone())
            .ok_or_else(|| anyhow::anyhow!("That startup is unavailable."))?;
        if self.credits < amount {
            bail!("Investment requires ${amount:.0}.");
        }
        self.credits -= amount;
        self.rivals[rival_index].cash += amount;
        self.market.investments.push(RivalInvestment {
            rival_index,
            amount,
        });
        if self.market.investments.len() > 6 {
            self.market.investments.remove(0);
        }
        self.add_market_headline(
            format!("Invested ${amount:.0} in {rival_name}."),
            [34, 211, 238],
        );
        Ok(())
    }

    pub fn buy_back_equity(&mut self, amount: f64) -> Result<()> {
        if !amount.is_finite() || amount < 5_000.0 {
            bail!("Equity buyback must be at least $5,000.");
        }
        if self.market.buyback_remaining_seconds > 0.0 {
            bail!("An equity buyback is already active.");
        }
        if self.credits < amount {
            bail!("Equity buyback requires ${amount:.0}.");
        }
        self.credits -= amount;
        self.market.buyback_compute_bonus = 0.05;
        self.market.buyback_remaining_seconds = 120.0;
        Ok(())
    }

    pub fn bid_chip_auction(&mut self) -> Result<()> {
        if self.market.chip_auction_remaining_seconds <= 0.0 {
            bail!("There is no active GPU shipment auction.");
        }
        if let Some(rival_index) = self.market.chip_auction_rival {
            let rival = self
                .rivals
                .get(rival_index)
                .map_or("A rival", |rival| rival.name.as_str());
            bail!("{rival} won the chip shipment auction.");
        }
        let rack_cost = self.build_cost(RegionId::TokyoHq, BuildingKind::GpuRack);
        let total_cost = 15_000.0 + rack_cost;
        if self.credits < total_cost {
            bail!("Securing the chip shipment and installing its rack costs ${total_cost:.0}.");
        }
        self.build(RegionId::TokyoHq, BuildingKind::GpuRack)?;
        self.credits -= 15_000.0;
        self.market.chip_auction_remaining_seconds = 0.0;
        self.market.chip_auction_rival = None;
        self.market.gpu_shortage_remaining_seconds = 0.0;
        self.add_market_headline(
            "Chip shipment secured; Tokyo received one GPU rack.".to_owned(),
            [74, 222, 128],
        );
        Ok(())
    }

    pub fn total_load(&self) -> f32 {
        let power = self
            .nodes
            .iter()
            .filter(|node| node.owned)
            .map(facility_power_demand_kw)
            .sum::<f32>();
        (power / self.power_capacity_kw()).clamp(0.0, 1.0)
    }

    pub fn power_capacity_kw(&self) -> f32 {
        self.nodes
            .iter()
            .filter(|node| node.owned)
            .map(facility_power_capacity_kw)
            .sum::<f32>()
            .max(120.0)
    }

    pub fn cooling_load(&self) -> f32 {
        let total_heat = self
            .nodes
            .iter()
            .filter(|node| node.owned)
            .map(|node| rack_heat_kw(node) * (1.0 + node.asic_fabrication_tier as f32 * 0.08))
            .sum::<f32>();
        let total_cooling = self
            .nodes
            .iter()
            .filter(|node| node.owned)
            .map(|node| facility_cooling_capacity_kw(node, self.cooling_efficiency_bonus()))
            .sum::<f32>();
        if total_cooling <= 0.0 {
            0.0
        } else {
            (total_heat / total_cooling).clamp(0.0, 1.0)
        }
    }

    pub fn node(&self, id: RegionId) -> &FacilityNode {
        self.nodes
            .iter()
            .find(|node| node.id == id)
            .expect("all configured hubs must have a state")
    }

    pub fn player_data_center_count(&self) -> usize {
        self.nodes.iter().filter(|node| node.owned).count() + self.player_data_centers.len()
    }

    pub fn rival_data_center_count(&self, rival_index: usize) -> Option<usize> {
        self.rivals.get(rival_index).map(|rival| rival.hubs.len())
    }

    pub fn all_data_center_locations(&self) -> Vec<(f64, f64)> {
        let mut locations = self
            .nodes
            .iter()
            .filter(|node| node.owned)
            .map(|node| {
                let spec = node.id.spec();
                (f64::from(spec.latitude), f64::from(spec.longitude))
            })
            .collect::<Vec<_>>();
        locations.extend(
            self.player_data_centers
                .iter()
                .map(|center| (center.latitude, center.longitude)),
        );
        locations.extend(
            self.rivals
                .iter()
                .filter(|rival| rival.active)
                .flat_map(|rival| rival.hubs.iter().map(RivalHub::coordinates)),
        );
        locations
    }

    pub fn validate_data_center_position(&self, latitude: f64, longitude: f64) -> Result<()> {
        if !is_land(latitude, longitude) {
            bail!("Cannot build on ocean — select land.");
        }
        if self.player_data_center_count() >= MAX_DATA_CENTERS_PER_CORP {
            bail!("Your corporation has reached the 10 data center limit.");
        }
        if !has_enough_spacing(latitude, longitude, &self.all_data_center_locations()) {
            bail!("Too close to another data center — move farther away.");
        }
        if !self.credits.is_finite() || self.credits < DATA_CENTER_BUILD_COST {
            bail!("Building a data center requires ${DATA_CENTER_BUILD_COST:.0}.");
        }
        Ok(())
    }

    pub fn place_data_center(&mut self, latitude: f64, longitude: f64) -> Result<()> {
        self.validate_data_center_position(latitude, longitude)?;
        self.credits -= DATA_CENTER_BUILD_COST;
        self.player_data_centers.push(PlayerDataCenter {
            latitude,
            longitude,
            level: 1,
        });
        self.add_market_headline(
            format!("New player data center commissioned at {latitude:.2}°, {longitude:.2}°."),
            [34, 211, 238],
        );
        Ok(())
    }

    pub fn node_stats(&self, id: RegionId) -> NodeStats {
        let spec = id.spec();
        let node = self.node(spec.id);
        let cooling_power =
            node.cooling_units as f32 * cooling_power_kw_per_unit(node.cooling_tier);
        let power_kw = if node.operational {
            facility_power_demand_kw(node)
        } else {
            cooling_power
        };
        let sunlight = solar_irradiance(
            id.spec().longitude,
            self.market.elapsed_seconds as f32,
            node.weather_delta_c,
        );
        let renewable_kw = renewable_output_kw(node, sunlight);
        let power_capacity = node.psu_tier.clamp(1, 10) as f32 * 120.0 + renewable_kw;
        let power_load_percent = facility_power_demand_kw(node) / power_capacity.max(1.0) * 100.0;
        let grid_import_kw = if node.grid_outage_remaining_seconds > 0.0 {
            0.0
        } else {
            (power_kw - renewable_kw).max(0.0)
        };
        let throttle = if node.temperature_c <= 85.0 {
            1.0
        } else {
            (1.0 - (node.temperature_c - 85.0) / 15.0).clamp(0.0, 1.0)
        };
        let brownout = (power_capacity / power_kw.max(1.0)).clamp(0.45, 1.0);
        let ddos = if node.ddos_remaining_seconds > 0.0 {
            (0.55 + node.security_tier as f32 * 0.075).min(0.95)
        } else {
            1.0
        };
        let compute_tflops = if node.owned && node.operational {
            rack_compute_by_specialization(node, specialization_compute_factor)
                * node.overclock.compute_multiplier()
                * throttle
                * (1.0 - node.wear * 0.45)
                * brownout
                * ddos
                * self.compute_multiplier()
                * load_balance_factor(
                    self.tech_is_unlocked(TechKind::DynamicLoadBalancing),
                    node.temperature_c,
                )
        } else {
            0.0
        };
        let training_allocation =
            (self.training_allocation() + self.model_lab.active_allocation()).clamp(0.0, 1.0);
        let tokens_per_second = (compute_tflops
            * (1.0 - training_allocation)
            * (1.0 + self.model_income_bonus())
            * if self.tech_is_unlocked(TechKind::SpeculativeDecoding) {
                2.0
            } else {
                1.0
            }) as f64
            * 1_000.0;
        let grid_rate = spec.electricity_rate
            * if node.incentive_remaining_seconds > 0.0 {
                0.7
            } else {
                1.0
            };
        let storage_income =
            f64::from(rack_specialization_count(node, RackSpecialization::Storage)) * 0.3;
        let upkeep = f64::from(node.backup_banks) * 0.015
            + f64::from(node.solar_arrays + node.wind_turbines) * 0.008
            + f64::from(node.smr_units) * 0.12;
        let net_income_per_second = if node.owned {
            tokens_per_second / 1_000.0 * 0.02 + storage_income
                - (grid_import_kw * grid_rate * 0.02 * self.power_cost_multiplier()) as f64
                - upkeep
        } else {
            0.0
        };
        NodeStats {
            power_kw,
            temperature_c: node.temperature_c,
            tokens_per_second,
            net_income_per_second,
            compute_tflops,
            operational: node.operational,
            power_capacity_kw: power_capacity,
            power_load_percent,
            grid_import_kw,
            renewable_kw,
            cooling_capacity_kw: facility_cooling_capacity_kw(
                node,
                self.cooling_efficiency_bonus(),
            ),
            wear_percent: node.wear * 100.0,
            fiber_capacity_gbps: fiber_capacity_gbps(node.fiber_tier),
            uptime_sla_percent: redundancy_sla_percent(node.redundancy_tier),
            latency_ms: self.node_latency_ms(id),
            power_tripped: node.power_tripped,
        }
    }

    pub fn net_income_per_second(&self) -> f64 {
        let facility_income = self
            .nodes
            .iter()
            .filter(|node| node.owned)
            .map(|node| self.node_stats(node.id).net_income_per_second)
            .sum::<f64>();
        let cfo_multiplier =
            1.0 + f64::from(self.executive_bonus(ExecutiveRole::ChiefFinancialOfficer)) * 0.08;
        facility_income * cfo_multiplier
            - f64::from(self.staff_count(StaffKind::MaintenanceCrew)) * 0.35
            - self.staff_payroll_per_second()
            + self.model_lab.api_revenue_per_second(
                self.tokens_per_second() * f64::from(self.market_demand_multiplier()),
            ) * f64::from(self.market.api_price / 20.0)
    }

    pub fn tokens_per_second(&self) -> f64 {
        self.nodes
            .iter()
            .filter(|node| node.owned)
            .map(|node| self.node_stats(node.id).tokens_per_second)
            .sum::<f64>()
            * self.model_lab.tps_contribution_multiplier()
    }

    pub fn valuation(&self) -> f64 {
        let infrastructure_value = self
            .nodes
            .iter()
            .filter(|node| node.owned)
            .map(|node| {
                node.rack_tiers
                    .iter()
                    .map(|tier| {
                        900.0
                            * f64::from(rack_compute_multiplier(*tier))
                            * (1.0 + f64::from(node.asic_fabrication_tier) * 0.12)
                    })
                    .sum::<f64>()
                    + node.cooling_units as f64 * 500.0
                    + node.uplinks as f64 * 650.0
                    + f64::from(node.psu_tier.saturating_sub(1)) * 450.0
                    + f64::from(node.backup_banks) * 600.0
                    + f64::from(node.solar_arrays) * 1_000.0
                    + f64::from(node.wind_turbines) * 2_000.0
                    + f64::from(node.smr_units) * 20_000.0
                    + f64::from(node.floor_phase.saturating_sub(1)) * 4_000.0
                    + f64::from(node.interconnect_tier.saturating_sub(1)) * 2_000.0
                    + f64::from(node.fiber_tier.saturating_sub(1)) * 500.0
            })
            .sum::<f64>();
        let base = self.credits
            + infrastructure_value * self.model_lab.hardware_value_multiplier()
            + self.subsea_cables.len() as f64 * 5_000.0;
        let special_val = if self.orbital_dc.unlocked {
            100_000.0 + f64::from(self.orbital_dc.racks) * 12_000.0
        } else {
            0.0
        } + if self.undersea_dc.unlocked {
            70_000.0 + f64::from(self.undersea_dc.pods) * 8_500.0
        } else {
            0.0
        };
        ((base + special_val + self.model_lab.capability_valuation_contribution())
            * self.macro_cycle.valuation_multiplier()
            - self.loans.principal_owed)
            .max(0.0)
    }

    pub fn active_nodes(&self) -> usize {
        self.nodes
            .iter()
            .filter(|node| node.owned && node.racks > 0)
            .count()
    }

    pub fn compute_multiplier_display(&self) -> f32 {
        self.compute_multiplier()
    }

    pub fn active_training(&self) -> Option<(ModelKind, f32, f32)> {
        self.active_training.as_ref().map(|training| {
            (
                training.model,
                training.progress_seconds,
                training.model.training_seconds(),
            )
        })
    }

    pub fn start_training(&mut self, model: ModelKind, allocation: f32) -> Result<()> {
        if self.model_lab.active_model_id.is_some() {
            bail!("Finish or clear the Frontier Lab run before starting legacy training.");
        }
        if self.active_training.is_some() {
            bail!("A model is already training.");
        }
        if self.trained_models.contains(&model) {
            bail!("{} is already trained.", model.name());
        }
        if !allocation.is_finite() || !(0.05..=0.75).contains(&allocation) {
            bail!("Training allocation must be between 5% and 75%.");
        }
        if self.tokens_per_second() <= 0.0 {
            bail!("Bring a GPU rack online before training a model.");
        }
        self.active_training = Some(ModelTraining {
            model,
            progress_seconds: 0.0,
            allocation,
        });
        Ok(())
    }

    pub fn accept_contract(&mut self, index: usize) -> Result<()> {
        if self.active_contract.is_some() {
            bail!("Complete or fail the active contract first.");
        }
        if index >= self.contract_offers.len() {
            bail!("That contract offer is no longer available.");
        }
        if let Some(tech) = self.contract_offers[index].required_tech {
            if !self.tech_is_unlocked(tech) {
                bail!(
                    "{} is required before bidding on this contract.",
                    tech.name()
                );
            }
        }
        if let Some(region) = self.contract_offers[index].required_region {
            if !self.node(region).owned {
                bail!(
                    "{} requires an operationally owned {} hub.",
                    self.contract_offers[index].category.name(),
                    region.spec().name
                );
            }
        }
        self.active_contract = Some(self.contract_offers.remove(index));
        Ok(())
    }

    pub fn configure_contract_auto_accept(
        &mut self,
        enabled: bool,
        minimum_reward_per_second: f64,
        maximum_stars: u8,
    ) -> Result<()> {
        if !minimum_reward_per_second.is_finite() || minimum_reward_per_second < 0.0 {
            bail!("Auto-accept reward threshold must be finite and non-negative.");
        }
        if !(1..=5).contains(&maximum_stars) {
            bail!("Auto-accept difficulty must be between one and five stars.");
        }
        self.contract_management.auto_accept_enabled = enabled;
        self.contract_management.minimum_reward_per_second = minimum_reward_per_second;
        self.contract_management.maximum_auto_accept_stars = maximum_stars;
        Ok(())
    }

    pub fn set_contract_hud_pinned(&mut self, pinned: bool) {
        self.contract_management.pinned_hud = pinned;
    }

    pub fn claim_black_box_grant(&mut self) -> Result<f64> {
        let required_reputation = self
            .contract_management
            .black_box_grants_claimed
            .saturating_add(1)
            .saturating_mul(500);
        if self.reputation < required_reputation {
            bail!("A black-box grant requires {required_reputation} reputation.");
        }
        let reward = 20_000.0
            * f64::from(
                self.contract_management
                    .black_box_grants_claimed
                    .saturating_add(1),
            );
        self.contract_management.black_box_grants_claimed = self
            .contract_management
            .black_box_grants_claimed
            .saturating_add(1);
        self.credits += reward;
        self.research.points += 500.0;
        Ok(reward)
    }

    pub fn start_consortium_project(&mut self, kind: ProjectKind) -> Result<()> {
        if self
            .consortium_projects
            .iter()
            .any(|project| project.active)
        {
            bail!("Complete the active consortium megaproject before starting another.");
        }
        let Some(project_index) = self
            .consortium_projects
            .iter()
            .position(|project| project.kind == kind)
        else {
            bail!("That consortium project is unavailable.");
        };
        if self.consortium_projects[project_index].completed {
            bail!("{} has already been completed.", kind.name());
        }
        let reputation_required = match kind {
            ProjectKind::GlobalWeatherTwin => 25,
            ProjectKind::ProteinFoldingGrid => 75,
            ProjectKind::LunarRelay => 180,
        };
        if self.reputation < reputation_required {
            bail!(
                "{} reputation is required to fund {}.",
                reputation_required,
                kind.name()
            );
        }
        let cost = kind.funding_cost();
        if self.credits < cost {
            bail!("{} requires ${cost:.0} in consortium funding.", kind.name());
        }
        self.credits -= cost;
        self.consortium_projects[project_index].active = true;
        Ok(())
    }

    fn tick_consortium(
        &mut self,
        delta_seconds: f32,
        compute_tflops: f32,
        events: &mut Vec<SimulationEvent>,
    ) {
        let Some(index) = self
            .consortium_projects
            .iter()
            .position(|project| project.active)
        else {
            return;
        };
        let kind = self.consortium_projects[index].kind;
        let stage_requirement = kind.compute_requirement() / 3.0;
        let project = &mut self.consortium_projects[index];
        project.progress += compute_tflops * delta_seconds;
        while project.progress >= stage_requirement && project.stage < 3 {
            project.progress -= stage_requirement;
            project.stage += 1;
            events.push(SimulationEvent::ConsortiumStageCompleted(
                kind,
                project.stage,
            ));
        }
        if project.stage >= 3 {
            project.active = false;
            project.completed = true;
            let reward = kind.reward();
            self.credits += reward;
            self.reputation = self.reputation.saturating_add(50);
            self.contract_management.client_satisfaction =
                (self.contract_management.client_satisfaction + 8.0).min(100.0);
            events.push(SimulationEvent::ConsortiumProjectCompleted(kind, reward));
        }
    }

    fn update_trophies(&mut self, events: &mut Vec<SimulationEvent>) {
        let valuation = self.valuation();
        let best_player_elo = self.player_elo();
        let rivals_beaten = self
            .rivals
            .iter()
            .filter(|rival| rival.active)
            .all(|rival| {
                valuation > rival.valuation
                    && best_player_elo
                        > rival
                            .models
                            .iter()
                            .map(|model| model.elo)
                            .max()
                            .unwrap_or(0)
            });
        let achieved = [
            (TrophyKind::BillionValuation, valuation >= 1_000_000_000.0),
            (
                TrophyKind::TrillionValuation,
                valuation >= 1_000_000_000_000.0,
            ),
            (
                TrophyKind::HundredThousandTps,
                self.tokens_per_second() >= 100_000.0,
            ),
            (TrophyKind::RivalDominance, rivals_beaten),
        ];
        for (trophy, condition) in achieved {
            if condition && !self.contract_management.trophies.contains(&trophy) {
                self.contract_management.trophies.push(trophy);
                events.push(SimulationEvent::TrophyEarned(trophy));
            }
        }
    }

    pub fn uptime_percent(&self) -> f32 {
        let owned = self
            .nodes
            .iter()
            .filter(|node| node.owned && node.racks > 0);
        let total = owned.clone().count();
        if total == 0 {
            return 0.0;
        }
        owned.filter(|node| node.operational).count() as f32 / total as f32 * 100.0
    }

    pub fn latency_ms(&self) -> f32 {
        let owned = self
            .nodes
            .iter()
            .filter(|node| node.owned && node.racks > 0)
            .map(|node| self.node_latency_ms(node.id))
            .collect::<Vec<_>>();
        if owned.is_empty() {
            80.0
        } else {
            owned.iter().sum::<f32>() / owned.len() as f32
        }
    }

    pub fn route_inference_request(&self, origin: RegionId) -> Option<RegionId> {
        let load_balancing = self.tech_is_unlocked(TechKind::DynamicLoadBalancing);
        self.nodes
            .iter()
            .filter(|node| {
                node.owned
                    && node.operational
                    && node.racks > 0
                    && (rack_specialization_count(node, RackSpecialization::Inference) > 0
                        || rack_specialization_count(node, RackSpecialization::EdgeRouting) > 0)
                    && self.node_stats(node.id).compute_tflops >= 1.0
                    && self.node_has_inference_spare(node.id)
            })
            .min_by(|left, right| {
                let left_score = self.routing_latency(origin, left.id)
                    / load_balance_factor(load_balancing, left.temperature_c);
                let right_score = self.routing_latency(origin, right.id)
                    / load_balance_factor(load_balancing, right.temperature_c);
                left_score.total_cmp(&right_score)
            })
            .map(|node| node.id)
    }

    fn node_has_inference_spare(&self, id: RegionId) -> bool {
        let node = self.node(id);
        let expected_tps = self.node_stats(id).tokens_per_second;
        let bandwidth_capacity_tps = f64::from(fiber_capacity_gbps(node.fiber_tier) * 125_000.0);
        expected_tps < bandwidth_capacity_tps
    }

    fn node_latency_ms(&self, id: RegionId) -> f32 {
        let node = self.node(id);
        let uplink_capacity =
            node.uplinks.max(1) as f32 * (1.0 + node.fiber_tier.saturating_sub(1) as f32 * 0.55);
        let estimated_tps = rack_compute_by_specialization(node, specialization_compute_factor)
            * node.overclock.compute_multiplier()
            * 1_000.0;
        let bandwidth_load =
            estimated_tps / (fiber_capacity_gbps(node.fiber_tier) * 125_000.0).max(1.0);
        let saturation_penalty = (1.0 + (bandwidth_load - 0.75).max(0.0) * 3.0).min(3.0);
        let edge_share = rack_specialization_count(node, RackSpecialization::EdgeRouting) as f32
            / node.racks.max(1) as f32;
        let edge_bonus = 1.0 - edge_share * 0.28;
        let attack_penalty = if node.ddos_remaining_seconds > 0.0 {
            1.5 - node.security_tier as f32 * 0.08
        } else {
            1.0
        };
        let cable_bonus = if self
            .subsea_cables
            .iter()
            .any(|cable| cable.source == id || cable.destination == id)
        {
            0.72
        } else {
            1.0
        };
        let photonic = if self.tech_is_unlocked(TechKind::OpticalInterconnects) {
            0.5
        } else {
            1.0
        };
        (80.0 / uplink_capacity
            * edge_bonus
            * attack_penalty
            * cable_bonus
            * saturation_penalty
            * photonic)
            .max(2.0)
    }

    fn routing_latency(&self, origin: RegionId, destination: RegionId) -> f32 {
        if origin == destination {
            return self.node_latency_ms(destination).min(5.0);
        }
        let direct_cable = self.subsea_cables.iter().any(|cable| {
            (cable.source == origin && cable.destination == destination)
                || (cable.destination == origin && cable.source == destination)
        });
        let (origin_lon, origin_lat) = (origin.spec().longitude, origin.spec().latitude);
        let (dest_lon, dest_lat) = (destination.spec().longitude, destination.spec().latitude);
        let geo_delay = great_circle_distance_km(origin_lon, origin_lat, dest_lon, dest_lat)
            * if direct_cable { 0.00035 } else { 0.0015 };
        let photonic = if self.tech_is_unlocked(TechKind::OpticalInterconnects) {
            0.5
        } else {
            1.0
        };
        geo_delay * photonic + self.node_latency_ms(destination)
    }

    pub fn market_share_percent(&self) -> f32 {
        let rival_revenue = self
            .rivals
            .iter()
            .filter(|rival| rival.active)
            .map(|rival| rival.revenue_per_second.max(0.0))
            .sum::<f64>();
        let player_revenue = self.net_income_per_second().max(0.0);
        let total = player_revenue + rival_revenue;
        if total <= 0.0 {
            0.0
        } else {
            (player_revenue / total * 100.0) as f32
        }
    }

    pub fn net_bonus_percent(&self) -> f32 {
        let effective_income_multiplier = self.compute_multiplier()
            * (1.0 + self.model_income_bonus())
            / self.power_cost_multiplier();
        (effective_income_multiplier - 1.0) * 100.0
    }

    pub fn tech_is_unlocked(&self, tech: TechKind) -> bool {
        self.unlocked_tech.contains(&tech) || self.research_level(tech) > 0
    }

    pub fn research_level(&self, tech: TechKind) -> u32 {
        match tech {
            TechKind::AlgorithmicEfficiency => self
                .research
                .algorithmic_efficiency_level
                .max(u32::from(self.unlocked_tech.contains(&tech))),
            TechKind::ComputeOptimization => self
                .research
                .compute_optimization_level
                .max(u32::from(self.unlocked_tech.contains(&tech))),
            TechKind::CoolingOptimization => self
                .research
                .cooling_optimization_level
                .max(u32::from(self.unlocked_tech.contains(&tech))),
            _ => u32::from(self.unlocked_tech.contains(&tech)),
        }
    }

    pub fn research_status(&self, tech: TechKind) -> ResearchNodeStatus {
        if self.unlocked_tech.contains(&tech) || self.research_level(tech) >= tech.maximum_level() {
            return ResearchNodeStatus::Completed;
        }
        if self.research.queue.first() == Some(&tech) {
            return ResearchNodeStatus::Researching;
        }
        if self
            .research
            .queue
            .iter()
            .skip(1)
            .any(|queued| *queued == tech)
        {
            return ResearchNodeStatus::Queued;
        }
        if tech
            .prerequisites()
            .iter()
            .all(|prerequisite| self.prerequisite_researched_or_queued(*prerequisite))
            && self.reputation >= tech.reputation_required()
        {
            ResearchNodeStatus::Available
        } else {
            ResearchNodeStatus::Locked
        }
    }

    pub fn current_research_cost(&self) -> Option<f64> {
        self.research
            .queue
            .first()
            .map(|tech| self.tech_research_cost(*tech))
    }

    pub fn tech_research_cost(&self, tech: TechKind) -> f64 {
        tech.research_cost()
            * if tech.repeatable() {
                1.7_f64.powi(self.research_level(tech).min(20) as i32)
            } else {
                1.0
            }
    }

    pub fn queue_research(&mut self, tech: TechKind) -> Result<()> {
        let queued_levels = self
            .research
            .queue
            .iter()
            .filter(|queued| **queued == tech)
            .count() as u32;
        if self.research.queue.len() >= 3 {
            bail!("The research queue is full (maximum 3 technologies).");
        }
        if self.research_level(tech).saturating_add(queued_levels) >= tech.maximum_level() {
            bail!("{} has reached its maximum research level.", tech.name());
        }
        if self.unlocked_tech.contains(&tech) && !tech.repeatable() {
            bail!("{} is already researched.", tech.name());
        }
        if !tech.repeatable() && self.research.queue.contains(&tech) {
            bail!("{} is already in the research queue.", tech.name());
        }
        if self.reputation < tech.reputation_required() {
            bail!(
                "{} reputation required to queue {}.",
                tech.reputation_required(),
                tech.name()
            );
        }
        if tech
            .prerequisites()
            .iter()
            .any(|prerequisite| !self.prerequisite_researched_or_queued(*prerequisite))
        {
            bail!(
                "Complete the prerequisite technologies before researching {}.",
                tech.name()
            );
        }
        self.research.queue.push(tech);
        Ok(())
    }

    fn prerequisite_researched_or_queued(&self, tech: TechKind) -> bool {
        self.research_level(tech) > 0 || self.research.queue.contains(&tech)
    }

    pub fn cancel_research(&mut self, index: usize) -> Result<()> {
        if index >= self.research.queue.len() {
            bail!("That research queue entry no longer exists.");
        }
        self.research.queue.remove(index);
        if index == 0 {
            self.research.progress_points = 0.0;
        }
        Ok(())
    }

    pub fn set_research_funding(&mut self, funding: f32) -> Result<()> {
        if !funding.is_finite() {
            bail!("Research funding must be a finite value.");
        }
        self.research.funding = funding.clamp(0.0, 1.0);
        Ok(())
    }

    pub fn staff_count(&self, staff: StaffKind) -> u32 {
        self.staff
            .iter()
            .find(|(kind, _)| *kind == staff)
            .map_or(0, |(_, count)| *count)
    }

    pub fn staff_cap(&self) -> u32 {
        [7, 12, 25, 50, 77, 150]
            .get(self.staff_management.office_level.saturating_sub(1) as usize)
            .copied()
            .unwrap_or(150)
    }

    pub fn staff_cost(&self, staff: StaffKind) -> f64 {
        staff.base_cost() * 1.7_f64.powi(self.staff_count(staff) as i32)
    }

    pub fn hire_staff(&mut self, staff: StaffKind) -> Result<()> {
        if self.staff_management.roster.len() >= self.staff_cap() as usize {
            bail!("Expand the HQ office before hiring more staff.");
        }
        let cost = self.staff_cost(staff);
        if self.credits < cost {
            bail!("Hiring a {} costs ${cost:.0}.", staff.name());
        }
        self.credits -= cost;
        self.record_staff_hire(staff);
        let id = self.staff_management.next_member_id;
        self.staff_management.next_member_id = id.saturating_add(1);
        self.staff_management.roster.push(StaffMember {
            id,
            name: format!("{} {}", staff.name(), id),
            kind: staff,
            perk: perk_for_staff(staff),
            ..StaffMember::default()
        });
        Ok(())
    }

    pub fn hire_candidate(&mut self, candidate_id: u64) -> Result<()> {
        if self.staff_management.roster.len() >= self.staff_cap() as usize {
            bail!("Expand the HQ office before hiring more staff.");
        }
        let Some(index) = self
            .staff_management
            .candidates
            .iter()
            .position(|candidate| candidate.member.id == candidate_id)
        else {
            bail!("That specialist candidate is no longer available.");
        };
        let candidate = self.staff_management.candidates[index].clone();
        if self.credits < candidate.signing_bonus {
            bail!(
                "Signing {} requires ${:.0}.",
                candidate.member.name,
                candidate.signing_bonus
            );
        }
        self.credits -= candidate.signing_bonus;
        self.staff_management.candidates.remove(index);
        self.record_staff_hire(candidate.member.kind);
        let mut member = candidate.member;
        member.id = self.staff_management.next_member_id;
        self.staff_management.next_member_id = member.id.saturating_add(1);
        self.staff_management.roster.push(member);
        Ok(())
    }

    pub fn assign_staff(&mut self, member_id: u64, region: Option<RegionId>) -> Result<()> {
        if let Some(region) = region {
            if !self.node(region).owned {
                bail!("Assign specialists only to owned hubs.");
            }
        }
        let Some(member) = self
            .staff_management
            .roster
            .iter_mut()
            .find(|member| member.id == member_id)
        else {
            bail!("That staff member is no longer on the roster.");
        };
        member.assigned_region = region;
        Ok(())
    }

    pub fn assign_executive(&mut self, member_id: u64, role: Option<ExecutiveRole>) -> Result<()> {
        if !self
            .staff_management
            .roster
            .iter()
            .any(|member| member.id == member_id)
        {
            bail!("That staff member is no longer on the roster.");
        }
        if let Some(role) = role {
            for member in &mut self.staff_management.roster {
                if member.executive_role == Some(role) {
                    member.executive_role = None;
                }
            }
        }
        if let Some(member) = self
            .staff_management
            .roster
            .iter_mut()
            .find(|member| member.id == member_id)
        {
            member.executive_role = role;
        }
        Ok(())
    }

    pub fn set_staff_salary_multiplier(&mut self, multiplier: f32) -> Result<()> {
        if !multiplier.is_finite() || !(0.75..=2.5).contains(&multiplier) {
            bail!("Salary multiplier must be between 75% and 250%.");
        }
        self.staff_management.salary_multiplier = multiplier;
        Ok(())
    }

    pub fn set_staff_crunch(&mut self, enabled: bool) {
        self.staff_management.crunch_mode = enabled;
    }

    pub fn set_staff_academy(&mut self, enabled: bool) {
        self.staff_management.academy_enabled = enabled;
    }

    pub fn set_staff_auto_recruit(&mut self, enabled: bool) {
        self.staff_management.auto_recruit = enabled;
    }

    pub fn upgrade_staff_office(&mut self) -> Result<()> {
        let next_level = self.staff_management.office_level.saturating_add(1);
        let costs = [0.0, 5_000.0, 25_000.0, 100_000.0, 500_000.0, 2_000_000.0];
        if next_level as usize >= costs.len() {
            bail!("HQ office capacity is already at the 150-person maximum.");
        }
        let cost = costs[next_level as usize];
        if self.credits < cost {
            bail!("HQ office expansion costs ${cost:.0}.");
        }
        self.credits -= cost;
        self.staff_management.office_level = next_level;
        Ok(())
    }

    pub fn lay_off_staff(&mut self, member_id: u64) -> Result<f64> {
        let Some(index) = self
            .staff_management
            .roster
            .iter()
            .position(|member| member.id == member_id)
        else {
            bail!("That staff member is no longer on the roster.");
        };
        let member = &self.staff_management.roster[index];
        let severance = member.kind.base_cost() * member.rarity.salary_multiplier() * 2.0;
        if self.credits < severance {
            bail!("Severance for {} costs ${severance:.0}.", member.name);
        }
        self.credits -= severance;
        let kind = self.staff_management.roster.remove(index).kind;
        self.record_staff_departure(kind);
        Ok(severance)
    }

    pub fn refresh_staff_candidates(&mut self) -> Result<()> {
        let cost = 5_000.0;
        if self.credits < cost {
            bail!("A recruiter search costs ${cost:.0}.");
        }
        self.credits -= cost;
        self.staff_management.candidates = generate_staff_candidates(
            &mut self.event_rng_state,
            &mut self.staff_management.next_candidate_id,
        );
        self.staff_management.refresh_seconds = 0.0;
        Ok(())
    }

    fn record_staff_hire(&mut self, staff: StaffKind) {
        if let Some((_, count)) = self.staff.iter_mut().find(|(kind, _)| *kind == staff) {
            *count = count.saturating_add(1);
        } else {
            self.staff.push((staff, 1));
        }
    }

    fn record_staff_departure(&mut self, staff: StaffKind) {
        let Some(index) = self
            .staff
            .iter()
            .position(|(kind, count)| *kind == staff && *count > 0)
        else {
            return;
        };
        self.staff[index].1 -= 1;
        if self.staff[index].1 == 0 {
            self.staff.remove(index);
        }
    }

    fn staff_payroll_per_second(&self) -> f64 {
        self.staff_management
            .roster
            .iter()
            .map(|member| {
                member.kind.base_cost()
                    * member.rarity.salary_multiplier()
                    * (1.0 + f64::from(member.level.saturating_sub(1)) * 0.15)
                    * f64::from(self.staff_management.salary_multiplier)
                    / 86_400.0
            })
            .sum()
    }

    fn staff_perk_strength(&self, perk: StaffPerk) -> f32 {
        if self.staff_management.strike_remaining_seconds > 0.0 {
            return 0.0;
        }
        self.staff_management
            .roster
            .iter()
            .filter(|member| member.perk == perk && member.morale > 0.0)
            .map(|member| member.rarity.perk_multiplier() * (0.5 + member.morale / 200.0))
            .sum()
    }

    fn regional_staff_perk_strength(&self, perk: StaffPerk, region: RegionId) -> f32 {
        if self.staff_management.strike_remaining_seconds > 0.0 {
            return 0.0;
        }
        self.staff_management
            .roster
            .iter()
            .filter(|member| {
                member.perk == perk
                    && member.morale > 0.0
                    && member
                        .assigned_region
                        .is_none_or(|assigned| assigned == region)
            })
            .map(|member| member.rarity.perk_multiplier() * (0.5 + member.morale / 200.0))
            .sum()
    }

    fn tick_staff(&mut self, delta_seconds: f32, events: &mut Vec<SimulationEvent>) {
        self.staff_management.strike_remaining_seconds =
            (self.staff_management.strike_remaining_seconds - delta_seconds).max(0.0);
        let crunch = self.staff_management.crunch_mode
            && self.staff_management.strike_remaining_seconds <= 0.0;
        let salary_morale = (self.staff_management.salary_multiplier - 1.0).max(0.0) * 0.2;
        for member in &mut self.staff_management.roster {
            if crunch {
                member.morale = (member.morale - delta_seconds / 60.0 * 1.5).max(0.0);
                member.burnout = (member.burnout + delta_seconds / 60.0 * 1.1).min(100.0);
            } else {
                member.morale =
                    (member.morale + delta_seconds / 60.0 * (0.4 + salary_morale)).min(100.0);
                member.burnout = (member.burnout - delta_seconds / 60.0 * 0.6).max(0.0);
            }
        }
        self.staff_management.refresh_seconds += delta_seconds;
        while self.staff_management.refresh_seconds >= 180.0 {
            self.staff_management.refresh_seconds -= 180.0;
            self.staff_management.candidates = generate_staff_candidates(
                &mut self.event_rng_state,
                &mut self.staff_management.next_candidate_id,
            );
        }
        if self.staff_management.academy_enabled {
            self.staff_management.academy_seconds += delta_seconds;
            while self.staff_management.academy_seconds >= 600.0 {
                self.staff_management.academy_seconds -= 600.0;
                if let Some(member) = self
                    .staff_management
                    .roster
                    .iter_mut()
                    .filter(|member| member.rarity == StaffRarity::Junior)
                    .min_by_key(|member| member.level)
                {
                    member.rarity = StaffRarity::Senior;
                    member.level = member.level.saturating_add(1).min(10);
                    member.morale = (member.morale + 10.0).min(100.0);
                }
            }
        }
        self.staff_management.auto_recruit_seconds += delta_seconds;
        if self.staff_management.auto_recruit
            && self.staff_management.auto_recruit_seconds >= 60.0
            && self.staff_management.roster.len() < self.staff_cap() as usize
        {
            self.staff_management.auto_recruit_seconds %= 60.0;
            if let Some(candidate) = self
                .staff_management
                .candidates
                .iter()
                .max_by_key(|candidate| rarity_rank(candidate.member.rarity))
                .cloned()
                .filter(|candidate| self.credits >= candidate.signing_bonus)
            {
                self.credits -= candidate.signing_bonus;
                self.staff_management
                    .candidates
                    .retain(|available| available.member.id != candidate.member.id);
                self.record_staff_hire(candidate.member.kind);
                let mut member = candidate.member;
                member.id = self.staff_management.next_member_id;
                self.staff_management.next_member_id = member.id.saturating_add(1);
                self.staff_management.roster.push(member);
            }
        }
        if self.staff_management.crunch_mode
            && !self.staff_management.roster.is_empty()
            && self
                .staff_management
                .roster
                .iter()
                .map(|member| member.morale)
                .sum::<f32>()
                / self.staff_management.roster.len().max(1) as f32
                <= 10.0
        {
            self.staff_management.strike_check_seconds += delta_seconds;
            if self.staff_management.strike_check_seconds >= 60.0 {
                self.staff_management.strike_check_seconds = 0.0;
                if random_unit(&mut self.event_rng_state) < 0.25 {
                    self.staff_management.strike_remaining_seconds = 45.0;
                    events.push(SimulationEvent::StaffStrike);
                }
            }
        } else {
            self.staff_management.strike_check_seconds = 0.0;
        }
        let resigned = self
            .staff_management
            .roster
            .iter()
            .filter(|member| member.morale <= 0.0)
            .map(|member| (member.id, member.name.clone(), member.kind))
            .collect::<Vec<_>>();
        for (id, name, kind) in resigned {
            self.staff_management
                .roster
                .retain(|member| member.id != id);
            self.record_staff_departure(kind);
            events.push(SimulationEvent::StaffResigned(name));
        }
    }

    pub fn prestige_available(&self) -> bool {
        self.valuation() >= PRESTIGE_THRESHOLD
    }

    pub fn prestige(&mut self) -> Result<u64> {
        if !self.prestige_available() {
            bail!("Prestige requires a ${PRESTIGE_THRESHOLD:.0} empire valuation.");
        }
        let shards = (self.valuation() / PRESTIGE_THRESHOLD).floor() as u64
            + if self.agi_crisis.resolved { 2 } else { 0 };
        self.prestige_shards = self.prestige_shards.saturating_add(shards.max(1));
        self.prestige_count = self.prestige_count.saturating_add(1);
        self.credits = 1_000.0 * self.prestige_perks.starting_cash_multiplier();
        self.reputation = 0;
        self.nodes = Self::new().nodes;
        self.player_data_centers.clear();
        self.contract_offers = generate_contracts(
            self.contract_cycle,
            self.contract_management.client_satisfaction,
        );
        self.active_contract = None;
        self.trained_models.clear();
        self.active_training = None;
        self.unlocked_tech.clear();
        self.staff.clear();
        self.subsea_cables.clear();
        self.research = ResearchState::default();
        self.training_seconds = 0.0;
        self.loans = LoanState::default();
        self.global_blackout_seconds = 0.0;
        self.solar_storm_seconds = 0.0;
        self.macro_cycle = MacroCycle::Normal;
        self.agi_crisis = AgiCrisisState::default();
        self.orbital_dc = OrbitalDataCenter::default();
        self.undersea_dc = UnderseaDataCenter::default();
        Ok(shards.max(1))
    }

    fn compute_multiplier(&self) -> f32 {
        (1.0 + self.prestige_shards as f32 * 0.1
            + self.model_lab.permanent_tps_bonus
            + self.market.buyback_compute_bonus
            + self.research.compute_optimization_level as f32 * 0.02
            + if self.tech_is_unlocked(TechKind::NextGenerationGpus) {
                0.25
            } else {
                0.0
            })
            * self.research.compiler_efficiency
            * (1.0 + self.executive_bonus(ExecutiveRole::ChiefTechnologyOfficer) * 0.08)
            * if self.staff_management.strike_remaining_seconds > 0.0 {
                0.55
            } else if self.staff_management.crunch_mode && !self.staff_management.roster.is_empty()
            {
                1.25
            } else {
                1.0
            }
    }

    fn cooling_efficiency_bonus(&self) -> f32 {
        (1.0 + self.staff_count(StaffKind::ThermalEngineer) as f32 * 0.08
            + self.research.cooling_optimization_level as f32 * 0.03
            + self.executive_bonus(ExecutiveRole::ChiefOperatingOfficer) * 0.05
            + self.staff_perk_strength(StaffPerk::LiquidCoolingGuru) * 0.18
            + if self.tech_is_unlocked(TechKind::LiquidImmersionCooling) {
                0.35
            } else {
                0.0
            })
            * self.balance_pack.cooling_efficiency_multiplier
    }

    fn power_cost_multiplier(&self) -> f32 {
        (1.0 - self.staff_count(StaffKind::PowerAnalyst) as f32 * 0.05).max(0.65)
            * self.balance_pack.power_cost_multiplier as f32
    }

    fn executive_bonus(&self, role: ExecutiveRole) -> f32 {
        if self.staff_management.strike_remaining_seconds > 0.0 {
            return 0.0;
        }
        self.staff_management
            .roster
            .iter()
            .filter(|member| member.executive_role == Some(role))
            .map(|member| member.rarity.perk_multiplier())
            .sum()
    }

    fn training_allocation(&self) -> f32 {
        self.active_training
            .as_ref()
            .map_or(0.0, |training| training.allocation)
    }

    fn model_income_bonus(&self) -> f32 {
        self.trained_models
            .iter()
            .map(|model| model.reward_multiplier())
            .sum()
    }

    fn algorithmic_training_multiplier(&self) -> f32 {
        (1.0 + self.research.algorithmic_efficiency_level as f32 * 0.1)
            * if self.boosts.training_2x_remaining_secs > 0.0 {
                2.0
            } else {
                1.0
            }
            * if self.smart_power_arbitrage {
                1.12
            } else {
                1.0
            }
            * self.balance_pack.training_speed_multiplier
    }

    fn inference_income_multiplier(&self) -> f64 {
        let sparse_cost_saving = if self.tech_is_unlocked(TechKind::SparseActivation) {
            1.0 / 0.6
        } else {
            1.0
        };
        let speculative = if self.tech_is_unlocked(TechKind::SpeculativeDecoding) {
            2.0
        } else {
            1.0
        };
        let cdn = if self.tech_is_unlocked(TechKind::GlobalCdnEdgeCaching) {
            1.0 + self.nodes.iter().filter(|node| !node.owned).count() as f64 * 0.2
        } else {
            1.0
        };
        sparse_cost_saving * speculative * cdn
    }

    fn tick_contract(&mut self, delta_seconds: f32, events: &mut Vec<SimulationEvent>) {
        if self.active_contract.is_none() && self.contract_management.auto_accept_enabled {
            let offer_index = self.contract_offers.iter().position(|contract| {
                let payout_rate =
                    contract.credits_reward / f64::from(contract.required_seconds.max(1.0));
                payout_rate >= self.contract_management.minimum_reward_per_second
                    && contract.difficulty_stars
                        <= self.contract_management.maximum_auto_accept_stars
                    && !contract.emergency
                    && contract
                        .required_tech
                        .is_none_or(|tech| self.tech_is_unlocked(tech))
                    && contract
                        .required_region
                        .is_none_or(|region| self.node(region).owned)
            });
            if let Some(index) = offer_index {
                let contract = self.contract_offers.remove(index);
                events.push(SimulationEvent::ContractAutoAccepted(
                    contract.category.name().to_owned(),
                ));
                self.active_contract = Some(contract);
            }
        }
        let compute = self.tokens_per_second() as f32 / 1_000.0;
        let uptime = self.uptime_percent();
        let latency = self.latency_ms();
        let required_tech_qualified = self
            .active_contract
            .as_ref()
            .and_then(|contract| contract.required_tech)
            .map_or(true, |tech| self.tech_is_unlocked(tech));
        let Some(mut contract) = self.active_contract.take() else {
            if self.valuation() >= 1_000_000.0 {
                self.contract_management.inactivity_seconds += delta_seconds;
                while self.contract_management.inactivity_seconds >= 3_600.0 {
                    self.contract_management.inactivity_seconds -= 3_600.0;
                    self.reputation = self.reputation.saturating_sub(1);
                    self.contract_management.client_satisfaction =
                        (self.contract_management.client_satisfaction - 0.1).max(0.0);
                }
            } else {
                self.contract_management.inactivity_seconds = 0.0;
            }
            return;
        };
        contract.time_limit_seconds -= delta_seconds;
        contract.breach_cooldown_seconds =
            (contract.breach_cooldown_seconds - delta_seconds).max(0.0);
        let qualified = compute >= contract.required_tflops
            && uptime >= contract.minimum_uptime
            && latency <= contract.maximum_latency_ms
            && contract
                .required_region
                .is_none_or(|region| self.node(region).owned && self.node(region).operational)
            && required_tech_qualified;
        if qualified {
            contract.progress_seconds += delta_seconds;
        } else {
            contract.progress_seconds = (contract.progress_seconds - delta_seconds * 2.0).max(0.0);
        }
        if contract.recurring
            && (uptime < contract.minimum_uptime || latency > contract.maximum_latency_ms)
            && contract.breach_cooldown_seconds == 0.0
        {
            let reduction = self.staff_perk_strength(StaffPerk::ContractNegotiator) * 0.2;
            let penalty = contract.breach_penalty_credits * f64::from(1.0 - reduction);
            self.credits = (self.credits - penalty).max(0.0);
            self.reputation = self.reputation.saturating_sub(1);
            self.contract_management.client_satisfaction =
                (self.contract_management.client_satisfaction - 0.5).max(0.0);
            contract.breach_cooldown_seconds = 30.0;
            events.push(SimulationEvent::ContractBreached(
                contract.category.name().to_owned(),
                penalty,
            ));
        }
        if contract.progress_seconds >= contract.required_seconds {
            let reward_bonus = 1.0 + self.staff_perk_strength(StaffPerk::ContractNegotiator) * 0.1;
            let reward = contract.credits_reward * f64::from(reward_bonus);
            self.credits += reward;
            self.reputation = self.reputation.saturating_add(contract.reputation_reward);
            self.contract_management.client_satisfaction =
                (self.contract_management.client_satisfaction + 2.0).min(100.0);
            if contract.recurring {
                contract.required_seconds = contract.retainer_cycle_seconds.max(30.0);
                contract.time_limit_seconds = contract.retainer_cycle_seconds + 30.0;
                contract.progress_seconds = 0.0;
                contract.breach_cooldown_seconds = 0.0;
                self.active_contract = Some(contract);
                events.push(SimulationEvent::ContractRetainerPaid(reward));
            } else {
                self.contracts_completed_count = self.contracts_completed_count.saturating_add(1);
                events.push(SimulationEvent::ContractCompleted(reward));
                self.refresh_contracts();
            }
        } else if contract.time_limit_seconds <= 0.0 {
            let penalty = contract.breach_penalty_credits
                * f64::from(1.0 - self.staff_perk_strength(StaffPerk::ContractNegotiator) * 0.2);
            self.credits = (self.credits - penalty).max(0.0);
            self.reputation = self
                .reputation
                .saturating_sub(6 + u32::from(contract.difficulty_stars) * 3);
            self.contract_management.client_satisfaction =
                (self.contract_management.client_satisfaction
                    - f32::from(contract.difficulty_stars) * 2.0)
                    .max(0.0);
            events.push(SimulationEvent::ContractBreached(
                contract.category.name().to_owned(),
                penalty,
            ));
            events.push(SimulationEvent::ContractFailed);
            if contract.recurring {
                contract.progress_seconds = 0.0;
                contract.time_limit_seconds = contract.retainer_cycle_seconds + 30.0;
                contract.breach_cooldown_seconds = 30.0;
                self.active_contract = Some(contract);
            } else {
                self.refresh_contracts();
            }
        } else {
            self.active_contract = Some(contract);
        }
    }

    fn tick_training(&mut self, delta_seconds: f32, events: &mut Vec<SimulationEvent>) {
        let training_speed = self.algorithmic_training_multiplier();
        let compute_tflops = self
            .nodes
            .iter()
            .filter(|node| node.owned && node.operational)
            .map(|node| node.racks as f32 * BASE_TFLOPS_PER_RACK)
            .sum::<f32>()
            * self.compute_multiplier();
        let Some(training) = &mut self.active_training else {
            return;
        };
        if compute_tflops <= 0.0 {
            return;
        }
        training.progress_seconds += delta_seconds
            * (compute_tflops / BASE_TFLOPS_PER_RACK).sqrt()
            * training.allocation
            * training_speed;
        if training.progress_seconds >= training.model.training_seconds() {
            let completed = self
                .active_training
                .take()
                .expect("active training exists")
                .model;
            self.trained_models.push(completed);
            events.push(SimulationEvent::ModelCompleted(completed));
        }
    }

    fn tick_research(
        &mut self,
        delta_seconds: f32,
        cluster_compute_tflops: f32,
        compute_online: bool,
        events: &mut Vec<SimulationEvent>,
    ) {
        let open_source_models = self
            .model_lab
            .models
            .iter()
            .filter(|model| model.open_source && model.status == ModelStatus::Ready)
            .count() as f64;
        let base_rate = (if compute_online { 0.02 } else { 0.0 })
            + f64::from(self.staff_count(StaffKind::ResearchScientist)) * 0.2
            + open_source_models * 0.08
            + f64::from((cluster_compute_tflops - 40.0).max(0.0)) * 0.002;
        let funding_cost = f64::from(self.research.funding) * f64::from(delta_seconds) * 0.5;
        let funded_fraction = if funding_cost > 0.0 {
            (self.credits / funding_cost).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let multiplier = (1.0 + f64::from(self.research.funding) * funded_fraction)
            * f64::from(self.model_lab.research_speed_multiplier())
            * f64::from(self.prestige_perks.rp_speed_multiplier())
            * f64::from(self.balance_pack.research_speed_multiplier);
        let rp_rate = base_rate * multiplier;
        let actual_funding_cost = funding_cost * funded_fraction;
        self.credits = (self.credits - actual_funding_cost).max(0.0);
        self.research.points_per_second = rp_rate;
        self.research.points += rp_rate * f64::from(delta_seconds);

        if self.tech_is_unlocked(TechKind::SelfImprovingCompiler) {
            self.research.compiler_seconds += f64::from(delta_seconds);
            while self.research.compiler_seconds >= 86_400.0 {
                self.research.compiler_seconds -= 86_400.0;
                self.research.compiler_efficiency =
                    (self.research.compiler_efficiency * 1.01).min(10_000.0);
            }
        }

        let mut completions = 0;
        while completions < 3 {
            let Some(tech) = self.research.queue.first().copied() else {
                break;
            };
            let cost = self.current_research_cost().unwrap_or(tech.research_cost());
            let remaining = (cost - self.research.progress_points).max(0.0);
            if self.research.points + f64::EPSILON < remaining {
                self.research.progress_points += self.research.points;
                self.research.points = 0.0;
                break;
            }
            self.research.points = (self.research.points - remaining).max(0.0);
            self.research.progress_points = 0.0;
            self.research.queue.remove(0);
            match tech {
                TechKind::AlgorithmicEfficiency => {
                    self.research.algorithmic_efficiency_level =
                        self.research.algorithmic_efficiency_level.saturating_add(1)
                }
                TechKind::ComputeOptimization => {
                    self.research.compute_optimization_level =
                        self.research.compute_optimization_level.saturating_add(1)
                }
                TechKind::CoolingOptimization => {
                    self.research.cooling_optimization_level =
                        self.research.cooling_optimization_level.saturating_add(1)
                }
                _ if !self.unlocked_tech.contains(&tech) => self.unlocked_tech.push(tech),
                _ => {}
            }
            if self.tech_is_unlocked(TechKind::PatentLicensing) {
                self.research.patents_filed = self.research.patents_filed.saturating_add(1);
            } else if tech != TechKind::PatentLicensing {
                self.research.unpatented_tech.push(tech);
            }
            events.push(SimulationEvent::ResearchCompleted(tech));
            completions += 1;
        }

        if self.research.queue.is_empty() {
            self.research.progress_points = 0.0;
        }
        self.tick_espionage(delta_seconds, events);
    }

    fn tick_espionage(&mut self, delta_seconds: f32, events: &mut Vec<SimulationEvent>) {
        if self.research.unpatented_tech.is_empty()
            || self.tech_is_unlocked(TechKind::IndustrialEspionageDefense)
        {
            self.research.espionage_timer = 0.0;
            return;
        }
        self.research.espionage_timer += delta_seconds;
        if self.research.espionage_timer < 600.0 {
            return;
        }
        self.research.espionage_timer -= 600.0;
        if random_unit(&mut self.event_rng_state) < 0.01 {
            let tech = self.research.unpatented_tech.remove(0);
            match tech {
                TechKind::AlgorithmicEfficiency => {
                    self.research.algorithmic_efficiency_level =
                        self.research.algorithmic_efficiency_level.saturating_sub(1);
                }
                TechKind::ComputeOptimization => {
                    self.research.compute_optimization_level =
                        self.research.compute_optimization_level.saturating_sub(1);
                }
                TechKind::CoolingOptimization => {
                    self.research.cooling_optimization_level =
                        self.research.cooling_optimization_level.saturating_sub(1);
                }
                _ => self.unlocked_tech.retain(|unlocked| *unlocked != tech),
            }
            events.push(SimulationEvent::TechnologyStolen(tech));
        }
    }

    fn refresh_contracts(&mut self) {
        self.contract_cycle = self.contract_cycle.wrapping_add(1);
        self.contract_offers = generate_contracts(
            self.contract_cycle,
            self.contract_management.client_satisfaction,
        );
    }

    pub fn unlock(&mut self, id: RegionId) -> Result<()> {
        let spec = id.spec();
        let node = self.node(id);
        if node.owned {
            bail!("{} is already online.", spec.name);
        }
        if !self.sandbox_mode {
            if self.credits < spec.unlock_cost {
                bail!("Unlocking {} requires more credits.", spec.name);
            }
            if self.reputation < spec.reputation_required {
                bail!(
                    "{} reputation required to unlock {}.",
                    spec.reputation_required,
                    spec.name
                );
            }
            self.credits -= spec.unlock_cost;
        }
        let node = self.node_mut(spec.id);
        node.owned = true;
        node.uplinks = 1;
        node.level = 1;
        Ok(())
    }

    pub fn build(&mut self, id: RegionId, kind: BuildingKind) -> Result<()> {
        let node = self.node(id);
        if !node.owned {
            bail!("Unlock this hub before building there.");
        }
        let (cost, limit) = match kind {
            BuildingKind::GpuRack => (
                500.0
                    * 1.55_f64.powi(node.racks as i32)
                    * (1.0 + f64::from(node.rack_tier.saturating_sub(1)) * 0.25)
                    * (1.0 - f64::from(node.asic_fabrication_tier) * 0.08).max(0.5)
                    * if self.tech_is_unlocked(TechKind::ChipletPackaging) {
                        0.8
                    } else {
                        1.0
                    }
                    * self.prestige_perks.rack_cost_multiplier()
                    * if self.scenario.active == Some(ScenarioKind::GpuShortage2027) {
                        2.0
                    } else {
                        1.0
                    },
                floor_rack_slots(node.floor_phase) + self.prestige_perks.extra_rack_slots(),
            ),
            BuildingKind::CoolingUnit => (400.0 * 1.5_f64.powi(node.cooling_units as i32), 100),
            BuildingKind::Uplink => (700.0 * 1.8_f64.powi(node.uplinks as i32), 20),
        };
        let count = match kind {
            BuildingKind::GpuRack => node.racks,
            BuildingKind::CoolingUnit => node.cooling_units,
            BuildingKind::Uplink => node.uplinks,
        };
        if count >= limit {
            bail!("This hub has reached its current floor or hardware limit.");
        }
        let cost = cost
            * if node.incentive_remaining_seconds > 0.0 {
                0.7
            } else {
                1.0
            };
        if self.credits < cost {
            bail!("This upgrade costs ${cost:.0}.");
        }
        self.credits -= cost;
        if kind == BuildingKind::GpuRack {
            self.reputation = self.reputation.saturating_add(5);
        }
        let node = self.node_mut(id);
        match kind {
            BuildingKind::GpuRack => {
                node.racks += 1;
                node.rack_tiers.push(node.rack_tier.clamp(1, 10));
                node.rack_specializations.push(node.rack_specialization);
            }
            BuildingKind::CoolingUnit => node.cooling_units += 1,
            BuildingKind::Uplink => node.uplinks += 1,
        }
        Ok(())
    }

    pub fn build_cost(&self, id: RegionId, kind: BuildingKind) -> f64 {
        let node = self.node(id);
        let base = match kind {
            BuildingKind::GpuRack => {
                500.0
                    * 1.55_f64.powi(node.racks as i32)
                    * (1.0 + f64::from(node.rack_tier.saturating_sub(1)) * 0.25)
                    * (1.0 - f64::from(node.asic_fabrication_tier) * 0.08).max(0.5)
                    * if self.tech_is_unlocked(TechKind::ChipletPackaging) {
                        0.8
                    } else {
                        1.0
                    }
                    * f64::from(
                        (1.0 - self.staff_perk_strength(StaffPerk::ChipWhisperer) * 0.12).max(0.5),
                    )
            }
            BuildingKind::CoolingUnit => 400.0 * 1.5_f64.powi(node.cooling_units as i32),
            BuildingKind::Uplink => 700.0 * 1.8_f64.powi(node.uplinks as i32),
        };
        base * if self.market.gpu_shortage_remaining_seconds > 0.0 && kind == BuildingKind::GpuRack
        {
            2.0
        } else {
            1.0
        } * if node.incentive_remaining_seconds > 0.0 {
            0.7
        } else {
            1.0
        }
    }

    pub fn hardware_cost(&self, id: RegionId, purchase: HardwarePurchase) -> f64 {
        let node = self.node(id);
        let base = match purchase {
            HardwarePurchase::RackGeneration => node
                .rack_tiers
                .iter()
                .filter(|tier| **tier < 10)
                .map(|tier| 1_500.0 * 1.8_f64.powi(*tier as i32 - 1))
                .sum::<f64>(),
            HardwarePurchase::IndividualRack(index) => node
                .rack_tiers
                .get(index)
                .map_or(0.0, |tier| 1_500.0 * 1.8_f64.powi(*tier as i32 - 1)),
            HardwarePurchase::AsicFoundry => {
                12_000.0 * 2.0_f64.powi(node.asic_fabrication_tier as i32)
            }
            HardwarePurchase::Specialization => 300.0 * f64::from(node.racks),
            HardwarePurchase::IndividualSpecialization(index) => {
                if index < node.racks as usize {
                    300.0
                } else {
                    0.0
                }
            }
            HardwarePurchase::Psu => 1_000.0 * 1.75_f64.powi(node.psu_tier as i32 - 1),
            HardwarePurchase::BackupBank => 1_250.0 * 1.55_f64.powi(node.backup_banks as i32),
            HardwarePurchase::Renewable(kind) => {
                kind.cost() * 1.65_f64.powi(renewable_count(node, kind) as i32)
            }
            HardwarePurchase::Cooling => {
                let upgrade_cost = match node.cooling_tier {
                    CoolingTier::Air => CoolingTier::DirectToChip.upgrade_cost(),
                    CoolingTier::DirectToChip => CoolingTier::Immersion.upgrade_cost(),
                    CoolingTier::Immersion => 0.0,
                };
                upgrade_cost * f64::from(node.cooling_units)
            }
            HardwarePurchase::CampusExpansion => {
                6_000.0 * 3.2_f64.powi(node.floor_phase as i32 - 1)
            }
            HardwarePurchase::Redundancy => 2_500.0 * 3.0_f64.powi(node.redundancy_tier as i32 - 1),
            HardwarePurchase::Interconnect => {
                4_500.0 * 2.4_f64.powi(node.interconnect_tier as i32 - 1)
            }
            HardwarePurchase::Fiber => 750.0 * 1.8_f64.powi(node.fiber_tier as i32 - 1),
            HardwarePurchase::RegionalIncentive => 1_200.0,
            HardwarePurchase::SubseaCable(destination) => {
                10_000.0
                    + f64::from(great_circle_distance_km(
                        id.spec().longitude,
                        id.spec().latitude,
                        destination.spec().longitude,
                        destination.spec().latitude,
                    )) * 0.025
            }
            HardwarePurchase::Firewall => 1_500.0 * 2.1_f64.powi(node.security_tier as i32),
        };
        if node.incentive_remaining_seconds > 0.0
            && !matches!(
                purchase,
                HardwarePurchase::Specialization | HardwarePurchase::RegionalIncentive
            )
        {
            base * 0.7
        } else {
            base
        }
    }

    pub fn upgrade_rack_tier(&mut self, id: RegionId) -> Result<()> {
        let node = self.node(id);
        if !node.owned || node.racks == 0 {
            bail!("Build at least one rack at this owned hub before upgrading its generation.");
        }
        if node.rack_tiers.iter().all(|tier| *tier >= 10) {
            bail!("Racks are already at Quantum Hybrid tier (Lv. 10).");
        }
        let next_tier = node.rack_tiers.iter().copied().max().unwrap_or(1) + 1;
        let cost = self.hardware_cost(id, HardwarePurchase::RackGeneration);
        self.charge(cost, "Rack generation upgrade")?;
        let node = self.node_mut(id);
        for tier in &mut node.rack_tiers {
            *tier = tier.saturating_add(1).min(10);
        }
        node.rack_tier = node.rack_tiers.iter().copied().max().unwrap_or(1);
        node.level = node.level.max(next_tier).min(10);
        Ok(())
    }

    pub fn upgrade_individual_rack(&mut self, id: RegionId, rack_index: usize) -> Result<()> {
        let node = self.node(id);
        if !node.owned || rack_index >= node.rack_tiers.len() {
            bail!("Select an installed rack at an owned hub.");
        }
        let tier = node.rack_tiers[rack_index];
        if tier >= 10 {
            bail!("This rack already has Quantum Hybrid tier 10 hardware.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::IndividualRack(rack_index));
        self.charge(cost, "Rack generation upgrade")?;
        let node = self.node_mut(id);
        node.rack_tiers[rack_index] += 1;
        node.rack_tier = node.rack_tiers.iter().copied().max().unwrap_or(1);
        node.level = node.level.max(node.rack_tier).min(10);
        Ok(())
    }

    pub fn upgrade_asic_foundry(&mut self, id: RegionId) -> Result<()> {
        let node = self.node(id);
        if !node.owned || node.racks == 0 {
            bail!("An owned hub with racks is required to fabricate custom accelerators.");
        }
        if node.asic_fabrication_tier >= 5 {
            bail!("This hub already fabricates the highest custom ASIC / TPU tier.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::AsicFoundry);
        self.charge(cost, "ASIC / TPU foundry")?;
        self.node_mut(id).asic_fabrication_tier += 1;
        Ok(())
    }

    pub fn set_rack_specialization(
        &mut self,
        id: RegionId,
        specialization: RackSpecialization,
    ) -> Result<()> {
        let node = self.node(id);
        if !node.owned || node.racks == 0 {
            bail!("An owned hub with racks is required to assign a specialization.");
        }
        if node.rack_specialization == specialization {
            bail!(
                "This hub is already specialized for {}.",
                specialization.name()
            );
        }
        let cost = self.hardware_cost(id, HardwarePurchase::Specialization);
        self.charge(cost, "Rack reconfiguration")?;
        let node = self.node_mut(id);
        node.rack_specialization = specialization;
        node.rack_specializations
            .resize(node.racks as usize, specialization);
        node.rack_specializations.fill(specialization);
        Ok(())
    }

    pub fn set_individual_rack_specialization(
        &mut self,
        id: RegionId,
        rack_index: usize,
        specialization: RackSpecialization,
    ) -> Result<()> {
        let node = self.node(id);
        if !node.owned || rack_index >= node.rack_specializations.len() {
            bail!("Select an installed rack at an owned hub.");
        }
        if node.rack_specializations[rack_index] == specialization {
            bail!(
                "This rack is already assigned to {}.",
                specialization.name()
            );
        }
        let cost = self.hardware_cost(id, HardwarePurchase::IndividualSpecialization(rack_index));
        self.charge(cost, "Rack reconfiguration")?;
        self.node_mut(id).rack_specializations[rack_index] = specialization;
        Ok(())
    }

    pub fn set_overclock(&mut self, id: RegionId, profile: OverclockProfile) -> Result<()> {
        let node = self.node(id);
        if !node.owned || node.racks == 0 {
            bail!("An owned hub with racks is required to change its clock profile.");
        }
        if profile == OverclockProfile::Cryogenic
            && !self.tech_is_unlocked(TechKind::CryogenicCooling)
        {
            bail!("Research Cryo-Cooling before enabling the 180% overclock profile.");
        }
        self.node_mut(id).overclock = profile;
        Ok(())
    }

    pub fn upgrade_psu(&mut self, id: RegionId) -> Result<()> {
        let tier = self.node(id).psu_tier;
        if !self.node(id).owned {
            bail!("Unlock this hub before upgrading its power supply.");
        }
        if tier >= 10 {
            bail!("This hub already has the maximum PSU capacity.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::Psu);
        self.charge(cost, "PSU upgrade")?;
        self.node_mut(id).psu_tier = tier + 1;
        Ok(())
    }

    pub fn add_backup_bank(&mut self, id: RegionId) -> Result<()> {
        let banks = self.node(id).backup_banks;
        if !self.node(id).owned {
            bail!("Unlock this hub before installing backup power.");
        }
        if banks >= 10 {
            bail!("This hub has the maximum number of backup banks.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::BackupBank);
        self.charge(cost, "Backup bank")?;
        self.node_mut(id).backup_banks = banks + 1;
        Ok(())
    }

    pub fn build_renewable(&mut self, id: RegionId, kind: RenewableKind) -> Result<()> {
        let node = self.node(id);
        if !node.owned {
            bail!("Unlock this hub before building a power plant.");
        }
        if kind == RenewableKind::SmallModularReactor
            && !self.tech_is_unlocked(TechKind::SolidStateMicroReactors)
        {
            bail!("Research Solid-State Micro-Reactors before building nuclear campus power.");
        }
        let count = renewable_count(node, kind);
        if count >= 10 {
            bail!("This hub has reached the ten-unit limit for this energy source.");
        }
        let cost = kind.cost()
            * 1.65_f64.powi(count as i32)
            * if node.incentive_remaining_seconds > 0.0 {
                0.7
            } else {
                1.0
            };
        self.charge(cost, kind.name())?;
        let node = self.node_mut(id);
        match kind {
            RenewableKind::SolarArray => node.solar_arrays += 1,
            RenewableKind::WindTurbine => node.wind_turbines += 1,
            RenewableKind::SmallModularReactor => node.smr_units += 1,
        }
        Ok(())
    }

    pub fn upgrade_cooling(&mut self, id: RegionId) -> Result<()> {
        let node = self.node(id);
        if !node.owned || node.cooling_units == 0 {
            bail!("Install a cooling unit at this hub before upgrading its cooling loop.");
        }
        let next = match node.cooling_tier {
            CoolingTier::Air => CoolingTier::DirectToChip,
            CoolingTier::DirectToChip => {
                if !self.tech_is_unlocked(TechKind::LiquidImmersionCooling) {
                    bail!("Research Liquid Immersion Cooling before installing immersion tanks.");
                }
                CoolingTier::Immersion
            }
            CoolingTier::Immersion => bail!("This hub already uses immersion cooling."),
        };
        let cost = self.hardware_cost(id, HardwarePurchase::Cooling);
        self.charge(cost, "Cooling-loop upgrade")?;
        self.node_mut(id).cooling_tier = next;
        Ok(())
    }

    pub fn expand_floor(&mut self, id: RegionId) -> Result<()> {
        let phase = self.node(id).floor_phase;
        if !self.node(id).owned {
            bail!("Unlock this hub before expanding its campus.");
        }
        if phase >= 4 {
            bail!("This hub has reached Phase 4 megacampus capacity.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::CampusExpansion);
        self.charge(cost, "Campus expansion")?;
        self.node_mut(id).floor_phase = phase + 1;
        Ok(())
    }

    pub fn upgrade_redundancy(&mut self, id: RegionId) -> Result<()> {
        let tier = self.node(id).redundancy_tier;
        if !self.node(id).owned {
            bail!("Unlock this hub before adding redundant systems.");
        }
        if tier >= 4 {
            bail!("This hub already meets Tier IV redundancy.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::Redundancy);
        self.charge(cost, "Redundancy upgrade")?;
        self.node_mut(id).redundancy_tier = tier + 1;
        Ok(())
    }

    pub fn upgrade_interconnect(&mut self, id: RegionId) -> Result<()> {
        let tier = self.node(id).interconnect_tier;
        if !self.node(id).owned {
            bail!("Unlock this hub before adding a high-speed fabric.");
        }
        if tier >= 5 {
            bail!("This hub already has the maximum NVLink / InfiniBand tier.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::Interconnect);
        self.charge(cost, "Interconnect upgrade")?;
        self.node_mut(id).interconnect_tier = tier + 1;
        Ok(())
    }

    pub fn upgrade_fiber(&mut self, id: RegionId) -> Result<()> {
        let tier = self.node(id).fiber_tier;
        if !self.node(id).owned {
            bail!("Unlock this hub before upgrading its fiber uplink.");
        }
        if tier >= 10 {
            bail!("This hub already has maximum fiber capacity.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::Fiber);
        self.charge(cost, "Fiber capacity upgrade")?;
        self.node_mut(id).fiber_tier = tier + 1;
        Ok(())
    }

    pub fn activate_regional_incentive(&mut self, id: RegionId) -> Result<()> {
        let node = self.node(id);
        if !node.owned {
            bail!("Unlock this region to negotiate local incentives.");
        }
        if node.incentive_remaining_seconds > 0.0 {
            bail!("A regional incentive deal is already active.");
        }
        self.charge(1_200.0, "Regional incentive deal")?;
        self.node_mut(id).incentive_remaining_seconds = 180.0;
        Ok(())
    }

    pub fn build_subsea_cable(&mut self, source: RegionId, destination: RegionId) -> Result<()> {
        if source == destination {
            bail!("A private cable must connect two different hubs.");
        }
        if !self.node(source).owned || !self.node(destination).owned {
            bail!("Both hubs must be owned before building a private cable.");
        }
        if self.subsea_cables.iter().any(|cable| {
            (cable.source == source && cable.destination == destination)
                || (cable.destination == source && cable.source == destination)
        }) {
            bail!("A private cable already connects these hubs.");
        }
        let cost = self.hardware_cost(source, HardwarePurchase::SubseaCable(destination));
        self.charge(cost, "Private subsea cable")?;
        self.subsea_cables.push(SubseaCable {
            source,
            destination,
            broken_seconds: 0.0,
        });
        Ok(())
    }

    pub fn upgrade_security(&mut self, id: RegionId) -> Result<()> {
        let tier = self.node(id).security_tier;
        if !self.node(id).owned {
            bail!("Unlock this hub before installing its firewall.");
        }
        if tier >= 5 {
            bail!("This hub already has maximum DDoS protection.");
        }
        let cost = self.hardware_cost(id, HardwarePurchase::Firewall);
        self.charge(cost, "Firewall upgrade")?;
        self.node_mut(id).security_tier = tier + 1;
        Ok(())
    }

    pub fn decommission(&mut self, id: RegionId, kind: BuildingKind) -> Result<f64> {
        let node = self.node(id);
        if !node.owned {
            bail!("Only owned hubs can be decommissioned.");
        }
        let (count, base_cost, growth) = match kind {
            BuildingKind::GpuRack => (node.racks, 500.0, 1.55_f64),
            BuildingKind::CoolingUnit => (node.cooling_units, 400.0, 1.5),
            BuildingKind::Uplink => (node.uplinks, 700.0, 1.8),
        };
        if count == 0 {
            bail!(
                "There is no {} to salvage at this hub.",
                building_name(kind)
            );
        }
        if kind == BuildingKind::GpuRack && count <= 1 {
            bail!("Keep at least one GPU rack online at each owned hub.");
        }
        let rack_tier = node.rack_tiers.last().copied().unwrap_or(node.rack_tier);
        let factor = if kind == BuildingKind::GpuRack {
            (1.0 + f64::from(rack_tier.saturating_sub(1)) * 0.25)
                * (1.0 - f64::from(node.asic_fabrication_tier) * 0.08).max(0.5)
        } else {
            1.0
        };
        let refund = base_cost * growth.powi(count as i32 - 1) * factor * 0.55;
        let node = self.node_mut(id);
        match kind {
            BuildingKind::GpuRack => {
                node.racks -= 1;
                node.rack_tiers.pop();
                node.rack_specializations.pop();
                node.rack_tier = node.rack_tiers.iter().copied().max().unwrap_or(1);
                node.level = node.level.min(node.rack_tier.max(1));
            }
            BuildingKind::CoolingUnit => node.cooling_units -= 1,
            BuildingKind::Uplink => node.uplinks -= 1,
        }
        self.credits += refund;
        Ok(refund)
    }

    pub fn upgrade_all_racks(&mut self, id: RegionId) -> Result<()> {
        self.upgrade_rack_tier(id)
    }

    pub fn auto_balance_cooling(&mut self, id: RegionId) -> Result<u32> {
        let node = self.node(id);
        if !node.owned || node.racks == 0 {
            bail!("An owned hub with racks is required to balance cooling.");
        }
        let heat_kw = rack_heat_kw(node) * (1.0 + node.asic_fabrication_tier as f32 * 0.08);
        let cooling_per_unit = node.cooling_tier.capacity_kw()
            * ambient_cooling_factor(id)
            * self.cooling_efficiency_bonus()
            * redundancy_cooling_factor(node.redundancy_tier);
        let target_count = (heat_kw / (cooling_per_unit * 0.9)).ceil() as u32;
        let units_needed = target_count.saturating_sub(node.cooling_units);
        if units_needed == 0 {
            bail!("Cooling capacity is already balanced for this hub.");
        }
        if node.cooling_units + units_needed > 100 {
            bail!("This hub cannot fit enough cooling units to reach the target.");
        }
        let discount = if node.incentive_remaining_seconds > 0.0 {
            0.7
        } else {
            1.0
        };
        let cost = (node.cooling_units..node.cooling_units + units_needed)
            .map(|count| 400.0 * 1.5_f64.powi(count as i32))
            .sum::<f64>()
            * discount;
        self.charge(cost, "Cooling auto-balance")?;
        self.node_mut(id).cooling_units += units_needed;
        Ok(units_needed)
    }

    fn charge(&mut self, cost: f64, purchase: &str) -> Result<()> {
        if self.sandbox_mode {
            return Ok(());
        }
        if self.credits < cost {
            bail!("{purchase} costs ${cost:.0}.");
        }
        self.credits -= cost;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn save(&self) -> Result<()> {
        self.save_to(&save_path()?)
    }

    pub fn save_slot(&self, slot: u8) -> Result<()> {
        let slot = slot.clamp(1, 3);
        let path = save_slot_path(slot)?;
        self.save_to(&path)?;
        if slot == 1 {
            let _ = self.save_to(&save_path()?);
        }
        Ok(())
    }

    pub fn slot_exists(slot: u8) -> bool {
        save_slot_path(slot.clamp(1, 3))
            .map(|p| p.exists())
            .unwrap_or(false)
    }

    fn save_to(&self, path: &std::path::Path) -> Result<()> {
        let save = SaveFile {
            version: SAVE_VERSION,
            last_saved_unix_secs: current_unix_seconds(),
            simulation: self.clone(),
        };
        let contents =
            serde_json::to_vec_pretty(&save).context("Could not serialize empire save")?;
        let tmp_path = path.with_extension("json.tmp");
        fs::write(&tmp_path, &contents)
            .with_context(|| format!("Could not write {}", tmp_path.display()))?;
        if let Err(err) = fs::rename(&tmp_path, path) {
            if path.exists() {
                let _ = fs::remove_file(path);
                fs::rename(&tmp_path, path)
                    .with_context(|| format!("Could not rename to {}", path.display()))?;
            } else {
                return Err(err).with_context(|| format!("Could not rename to {}", path.display()));
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn load() -> Result<Self> {
        let path = save_path()?;
        Self::load_from(&path)
    }

    pub fn load_slot(slot: u8) -> Result<(Self, Option<OfflineSummary>)> {
        let slot = slot.clamp(1, 3);
        let path = save_slot_path(slot)?;
        let fallback = if !path.exists() && slot == 1 {
            save_path()?
        } else {
            path
        };
        Self::load_from_with_offline(&fallback)
    }

    pub fn export_save_json(&self) -> Result<String> {
        let save = SaveFile {
            version: SAVE_VERSION,
            last_saved_unix_secs: current_unix_seconds(),
            simulation: self.clone(),
        };
        serde_json::to_string_pretty(&save).context("Could not export save JSON")
    }

    pub fn import_save_json(json: &str) -> Result<Self> {
        let mut save: SaveFile = serde_json::from_str(json).context("Invalid save JSON string")?;
        if save.version != SAVE_VERSION {
            bail!("Unsupported save version {}.", save.version);
        }
        migrate_legacy_hardware(&mut save.simulation);
        migrate_legacy_market(&mut save.simulation);
        migrate_legacy_staff(&mut save.simulation);
        save.simulation.validate()?;
        Ok(save.simulation)
    }

    #[allow(dead_code)]
    fn load_from(path: &std::path::Path) -> Result<Self> {
        let (sim, _) = Self::load_from_with_offline(path)?;
        Ok(sim)
    }

    fn load_from_with_offline(path: &std::path::Path) -> Result<(Self, Option<OfflineSummary>)> {
        let contents = match fs::read(path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok((Self::new(), None))
            }
            Err(error) => {
                return Err(error).with_context(|| format!("Could not read {}", path.display()))
            }
        };
        let mut save: SaveFile = serde_json::from_slice(&contents)
            .with_context(|| format!("Invalid {}", path.display()))?;
        if save.version != SAVE_VERSION {
            bail!("Unsupported save version {}.", save.version);
        }
        migrate_legacy_hardware(&mut save.simulation);
        migrate_legacy_market(&mut save.simulation);
        migrate_legacy_staff(&mut save.simulation);
        save.simulation.validate()?;
        let offline = save
            .simulation
            .apply_offline_progress(save.last_saved_unix_secs);
        Ok((save.simulation, offline))
    }

    fn apply_offline_progress(&mut self, last_saved_unix_secs: u64) -> Option<OfflineSummary> {
        let now = current_unix_seconds();
        if last_saved_unix_secs == 0 || now <= last_saved_unix_secs {
            return None;
        }
        let elapsed = (now - last_saved_unix_secs).min(86_400);
        if elapsed < 30 {
            return None;
        }
        let passive_rate = self.net_income_per_second().max(0.0);
        let credits_earned = passive_rate * elapsed as f64 * 0.5;
        let training_gained = elapsed as f32 * 0.25;
        self.credits += credits_earned;
        self.training_seconds += training_gained;
        Some(OfflineSummary {
            elapsed_seconds: elapsed,
            credits_earned,
            training_seconds_gained: training_gained,
        })
    }

    pub fn spot_price_for_region(&self, region: RegionId) -> f64 {
        spot_price_multiplier(self.day_time_seconds, region.spec().longitude)
    }

    pub fn buy_boost(&mut self, kind: BoostKind) -> Result<()> {
        let cost = kind.shop_cost();
        self.charge(cost, kind.name())?;
        self.boosts.add_charge(kind, 1);
        Ok(())
    }

    pub fn activate_boost(&mut self, kind: BoostKind) -> Result<()> {
        if !self.boosts.consume_charge(kind) {
            bail!("No {} charges remaining.", kind.name());
        }
        if kind == BoostKind::InstantCool {
            for node in &mut self.nodes {
                if node.owned {
                    node.temperature_c = node.id.spec().ambient_c;
                    node.operational = true;
                }
            }
        }
        self.boosts_used_count = self.boosts_used_count.saturating_add(1);
        Ok(())
    }

    pub fn redeem_promo_code(&mut self, raw_code: &str) -> Result<String> {
        let code = raw_code.trim().to_uppercase();
        if code.is_empty() {
            bail!("Enter a promo code first.");
        }
        if self.redeemed_codes.iter().any(|c| c == &code) {
            bail!("Code {code} has already been redeemed.");
        }
        let summary = match code.as_str() {
            "MARWAN" => {
                self.credits += 5_000.0;
                self.boosts.add_charge(BoostKind::Income2x, 2);
                self.boosts.add_charge(BoostKind::InstantCool, 2);
                "MARWAN redeemed: +$5,000, 2x Income Boost (x2), Instant Cool (x2)!"
            }
            "LAUNCH" => {
                self.credits += 2_500.0;
                self.boosts.add_charge(BoostKind::Training2x, 1);
                "LAUNCH redeemed: +$2,500 and 2x Training Boost!"
            }
            "NEURAL" => {
                self.research.points += 120.0;
                self.boosts.add_charge(BoostKind::ZeroHeat, 1);
                "NEURAL redeemed: +120 RP and Zero Heat Boost!"
            }
            "OVERCLOCK" => {
                self.credits += 1_500.0;
                self.boosts.add_charge(BoostKind::ZeroHeat, 2);
                "OVERCLOCK redeemed: +$1,500 and Zero Heat Boost (x2)!"
            }
            "WINTER" => {
                self.seasonal_winter_enabled = true;
                self.boosts.add_charge(BoostKind::InstantCool, 2);
                "WINTER redeemed: Festive Snow & -15% Ambient Cooling enabled!"
            }
            _ => bail!("Unknown promo code '{code}'."),
        };
        self.redeemed_codes.push(code);
        Ok(summary.to_string())
    }

    pub fn check_daily_streak(&mut self) -> Option<(u32, f64)> {
        let today = current_unix_day();
        let reward = self.streak.check_login(today)?;
        self.credits += reward.1;
        if reward.0 >= 3 {
            self.boosts.add_charge(BoostKind::Income2x, 1);
        }
        Some(reward)
    }

    pub fn take_loan(&mut self, amount: f64) -> Result<()> {
        if !amount.is_finite() || amount <= 0.0 {
            bail!("Loan amount must be positive.");
        }
        let limit = LoanState::credit_limit(self.valuation(), self.reputation);
        if self.loans.principal_owed + amount > limit {
            bail!("Exceeds credit limit (${limit:.0}).");
        }
        self.loans.principal_owed += amount;
        self.loans.total_borrowed += amount;
        self.credits += amount;
        Ok(())
    }

    pub fn repay_loan(&mut self, amount: f64) -> Result<()> {
        if self.loans.principal_owed <= 0.0 {
            bail!("No active bank loan to repay.");
        }
        let pay = amount.min(self.loans.principal_owed).min(self.credits);
        if pay <= 0.0 {
            bail!("Insufficient credits to repay loan.");
        }
        self.credits -= pay;
        self.loans.principal_owed -= pay;
        if self.loans.principal_owed < 0.01 {
            self.loans.principal_owed = 0.0;
            self.debt_repaid_count = self.debt_repaid_count.saturating_add(1);
        }
        Ok(())
    }

    pub fn buy_prestige_perk(&mut self, kind: PrestigePerkKind) -> Result<()> {
        let current = self.prestige_perks.level(kind);
        if current >= kind.max_level() {
            bail!("{} is already maxed out.", kind.name());
        }
        let cost = kind.cost(current);
        if self.prestige_shards < cost {
            bail!("Requires {cost} Compute Shards.");
        }
        self.prestige_shards -= cost;
        self.prestige_perks.increment(kind);
        Ok(())
    }

    pub fn toggle_seasonal_event(&mut self) {
        self.seasonal_winter_enabled = !self.seasonal_winter_enabled;
    }

    pub fn toggle_sandbox_mode(&mut self) {
        self.sandbox_mode = !self.sandbox_mode;
        if self.sandbox_mode {
            self.credits = self.credits.max(1_000_000_000.0);
        }
    }

    pub fn set_balance_pack(&mut self, pack: BalancePack) {
        self.balance_pack = pack.sanitized();
    }

    fn check_achievements(&mut self, events: &mut Vec<SimulationEvent>) {
        let total_racks: u32 = self.nodes.iter().filter(|n| n.owned).map(|n| n.racks).sum();
        let owned_hubs = self.nodes.iter().filter(|n| n.owned).count();
        let all_operational = self.nodes.iter().filter(|n| n.owned).all(|n| n.operational);
        let renewables: u32 = self
            .nodes
            .iter()
            .filter(|n| n.owned)
            .map(|n| {
                u32::from(n.solar_arrays) + u32::from(n.wind_turbines) + u32::from(n.smr_units)
            })
            .sum();
        let has_smr = self.nodes.iter().any(|n| n.owned && n.smr_units > 0);
        let valuation = self.valuation();
        let models_count = self.trained_models.len() + self.model_lab.models.len();

        let checks = [
            (AchievementId::FirstRack, total_racks >= 2),
            (AchievementId::TenRacks, total_racks >= 10),
            (AchievementId::TwentyFiveRacks, total_racks >= 25),
            (AchievementId::FiftyRacks, total_racks >= 50),
            (AchievementId::HundredRacks, total_racks >= 100),
            (AchievementId::TwoHubs, owned_hubs >= 2),
            (AchievementId::FourHubs, owned_hubs >= 4),
            (
                AchievementId::GlobalMonopoly,
                owned_hubs >= RegionId::ALL.len(),
            ),
            (
                AchievementId::ZeroOutages,
                owned_hubs >= 3 && all_operational,
            ),
            (
                AchievementId::FirstContract,
                self.contracts_completed_count >= 1,
            ),
            (AchievementId::TenContracts, self.reputation >= 500),
            (AchievementId::FirstModel, models_count >= 1),
            (AchievementId::FiveModels, models_count >= 5),
            (
                AchievementId::Frontier100T,
                self.tech_is_unlocked(TechKind::QuantumErrorCorrection),
            ),
            (AchievementId::FirstTech, !self.unlocked_tech.is_empty()),
            (AchievementId::TenTechs, self.unlocked_tech.len() >= 10),
            (AchievementId::FirstMillion, valuation >= 1_000_000.0),
            (AchievementId::TenMillion, valuation >= 10_000_000.0),
            (AchievementId::HundredMillion, valuation >= 100_000_000.0),
            (AchievementId::Billionaire, valuation >= 1_000_000_000.0),
            (AchievementId::PrestigeOne, self.prestige_count >= 1),
            (AchievementId::PrestigeThree, self.prestige_shards >= 3),
            (AchievementId::PrestigeFive, self.prestige_shards >= 10),
            (AchievementId::GreenGrid, renewables >= 5),
            (AchievementId::NuclearPowered, has_smr),
            (
                AchievementId::SubseaArchitect,
                self.subsea_cables.len() >= 3,
            ),
            (AchievementId::DebtFree, self.debt_repaid_count >= 1),
            (AchievementId::PromoHunter, !self.redeemed_codes.is_empty()),
            (AchievementId::BoostMaster, self.boosts_used_count >= 1),
            (AchievementId::BlackoutSurvivor, self.outages_survived >= 1),
            (AchievementId::StormSurvivor, self.storms_survived >= 1),
            (AchievementId::SandboxExplorer, self.sandbox_mode),
        ];

        for (id, unlocked) in checks {
            if unlocked && !self.achievements.contains(&id) {
                self.achievements.push(id);
                events.push(SimulationEvent::AchievementUnlocked(id));
            }
        }
    }

    fn tick_section8(
        &mut self,
        delta_seconds: f32,
        valuation: f64,
        events: &mut Vec<SimulationEvent>,
    ) {
        if !self.agi_crisis.triggered && valuation >= PRESTIGE_THRESHOLD * 0.85 {
            self.agi_crisis.triggered = true;
            self.agi_crisis.active = true;
            self.agi_crisis.alignment_score = 45.0;
            self.agi_crisis.remaining_seconds = 90.0;
            events.push(SimulationEvent::AgiCrisisTriggered);
        }
        if self.agi_crisis.active {
            self.agi_crisis.remaining_seconds =
                (self.agi_crisis.remaining_seconds - delta_seconds).max(0.0);
            self.agi_crisis.alignment_score =
                (self.agi_crisis.alignment_score - delta_seconds * 0.45).clamp(0.0, 100.0);
            if self.agi_crisis.alignment_score >= 80.0 {
                self.agi_crisis.active = false;
                self.agi_crisis.resolved = true;
                events.push(SimulationEvent::AgiCrisisResolved);
            } else if self.agi_crisis.remaining_seconds <= 0.0 {
                self.agi_crisis.active = false;
                self.reputation = self.reputation.saturating_sub(50);
            }
        }

        if let Some(kind) = self.scenario.active {
            self.scenario.remaining_seconds =
                (self.scenario.remaining_seconds - delta_seconds).max(0.0);
            if self.scenario.remaining_seconds <= 0.0 {
                let passed = match kind {
                    ScenarioKind::GpuShortage2027 => {
                        self.credits > 0.0 && self.net_income_per_second() >= 0.0
                    }
                    ScenarioKind::GreenOnlyEmpire => {
                        let total_power: f32 = self
                            .nodes
                            .iter()
                            .filter(|n| n.owned)
                            .map(|n| self.node_stats(n.id).power_kw)
                            .sum();
                        let green_power: f32 = self
                            .nodes
                            .iter()
                            .filter(|n| n.owned)
                            .map(|n| self.node_stats(n.id).renewable_kw)
                            .sum();
                        total_power > 0.0 && (green_power / total_power) >= 0.75
                    }
                };
                self.scenario.active = None;
                if passed {
                    let reward = match kind {
                        ScenarioKind::GpuShortage2027 => 15_000.0,
                        ScenarioKind::GreenOnlyEmpire => 20_000.0,
                    };
                    self.credits += reward;
                    self.prestige_shards = self.prestige_shards.saturating_add(1);
                    if !self.scenario.completed.contains(&kind) {
                        self.scenario.completed.push(kind);
                    }
                    events.push(SimulationEvent::ScenarioCompleted(kind, reward));
                } else {
                    events.push(SimulationEvent::ScenarioFailed(kind));
                }
            }
        }

        self.weekly_report_seconds += delta_seconds;
        if self.weekly_report_seconds >= 120.0 {
            self.weekly_report_seconds -= 120.0;
            let base = self.last_week_valuation.max(1.0);
            let growth_pct = ((valuation - base) / base) * 100.0;
            self.last_week_valuation = valuation.max(1.0);
            let best_hub = self
                .nodes
                .iter()
                .filter(|n| n.owned)
                .map(|n| (n.id, self.node_stats(n.id).net_income_per_second))
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let top_rival = self
                .rivals
                .iter()
                .filter(|r| r.active)
                .max_by(|a, b| {
                    a.valuation
                        .partial_cmp(&b.valuation)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|r| (r.name.clone(), r.valuation));
            let report = BoardReport {
                week: self.weekly_report_week,
                valuation,
                growth_pct,
                best_hub: best_hub.map(|(id, _)| id),
                best_hub_net: best_hub.map_or(0.0, |(_, v)| v),
                top_rival: top_rival.as_ref().map(|(n, _)| n.clone()),
                top_rival_valuation: top_rival.map_or(0.0, |(_, v)| v),
            };
            self.weekly_report_week = self.weekly_report_week.saturating_add(1);
            self.pending_board_report = Some(report.clone());
            events.push(SimulationEvent::BoardReportReady(report));
        }
    }

    pub fn toggle_auto_overclock_governor(&mut self, region: RegionId) {
        let node = self.node_mut(region);
        node.auto_overclock_governor = !node.auto_overclock_governor;
        if !node.auto_overclock_governor {
            node.governor_target_overclock = None;
        }
    }

    pub fn save_hub_blueprint(&mut self, region: RegionId, name: String) -> Result<()> {
        let node = self.node(region);
        if !node.owned {
            bail!("Unlock this hub before saving a blueprint.");
        }
        let clean_name = if name.trim().is_empty() {
            format!("{} Preset", region.spec().name)
        } else {
            name.trim().to_string()
        };
        let bp = HubBlueprint {
            name: clean_name,
            racks: node.racks,
            cooling_units: node.cooling_units,
            uplinks: node.uplinks,
            cooling_tier: node.cooling_tier,
            rack_specialization: node.rack_specialization,
            overclock: node.overclock,
        };
        self.blueprints.push(bp);
        Ok(())
    }

    pub fn apply_hub_blueprint(&mut self, region: RegionId, index: usize) -> Result<u32> {
        let Some(bp) = self.blueprints.get(index).cloned() else {
            bail!("Blueprint not found.");
        };
        if !self.node(region).owned {
            bail!("Unlock this hub before stamping a blueprint.");
        }
        let mut built = 0_u32;
        while self.node(region).racks < bp.racks {
            if self.build(region, BuildingKind::GpuRack).is_err() {
                break;
            }
            built += 1;
        }
        while self.node(region).cooling_units < bp.cooling_units {
            if self.build(region, BuildingKind::CoolingUnit).is_err() {
                break;
            }
            built += 1;
        }
        while self.node(region).uplinks < bp.uplinks {
            if self.build(region, BuildingKind::Uplink).is_err() {
                break;
            }
            built += 1;
        }
        let node = self.node_mut(region);
        node.rack_specialization = bp.rack_specialization;
        for spec in &mut node.rack_specializations {
            *spec = bp.rack_specialization;
        }
        node.overclock = bp.overclock;
        Ok(built)
    }

    pub fn toggle_smart_power_arbitrage(&mut self) {
        self.smart_power_arbitrage = !self.smart_power_arbitrage;
    }

    pub fn cheapest_power_hub(&self) -> Option<(RegionId, f64)> {
        self.nodes
            .iter()
            .filter(|n| n.owned && n.operational)
            .map(|n| {
                let rate =
                    f64::from(n.id.spec().electricity_rate) * self.spot_price_for_region(n.id);
                (n.id, rate)
            })
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    }

    pub fn rolling_upgrade_rack(&mut self, region: RegionId) -> Result<usize> {
        let node = self.node(region);
        if !node.owned || !node.operational || node.temperature_c >= 80.0 {
            bail!("Hub must be online and below 80°C for zero-downtime rolling upgrades.");
        }
        let Some((idx, _)) = node
            .rack_tiers
            .iter()
            .enumerate()
            .filter(|(_, &tier)| tier < 10)
            .min_by_key(|(_, &tier)| tier)
        else {
            bail!("All racks in this hub are already Tier 10.");
        };
        self.upgrade_individual_rack(region, idx)?;
        Ok(idx)
    }

    pub fn unlock_orbital_dc(&mut self) -> Result<()> {
        if self.orbital_dc.unlocked {
            bail!("Orbital Data Center is already active.");
        }
        if !self.sandbox_mode {
            if self.reputation < OrbitalDataCenter::UNLOCK_REP {
                bail!("Requires {} reputation.", OrbitalDataCenter::UNLOCK_REP);
            }
            self.charge(OrbitalDataCenter::UNLOCK_COST, "Orbital Data Center")?;
        }
        self.orbital_dc.unlocked = true;
        self.orbital_dc.racks = 1;
        Ok(())
    }

    pub fn add_orbital_rack(&mut self) -> Result<()> {
        if !self.orbital_dc.unlocked {
            bail!("Unlock the Orbital Data Center first.");
        }
        let cost = self.orbital_dc.rack_cost();
        self.charge(cost, "Orbital Solar Rack")?;
        self.orbital_dc.racks += 1;
        Ok(())
    }

    pub fn unlock_undersea_dc(&mut self) -> Result<()> {
        if self.undersea_dc.unlocked {
            bail!("Undersea Data Center is already active.");
        }
        if !self.sandbox_mode {
            if self.reputation < UnderseaDataCenter::UNLOCK_REP {
                bail!("Requires {} reputation.", UnderseaDataCenter::UNLOCK_REP);
            }
            self.charge(UnderseaDataCenter::UNLOCK_COST, "Undersea Data Center")?;
        }
        self.undersea_dc.unlocked = true;
        self.undersea_dc.pods = 1;
        Ok(())
    }

    pub fn add_undersea_pod(&mut self) -> Result<()> {
        if !self.undersea_dc.unlocked {
            bail!("Unlock the Undersea Data Center first.");
        }
        let cost = self.undersea_dc.pod_cost();
        self.charge(cost, "Undersea Liquid Pod")?;
        self.undersea_dc.pods += 1;
        Ok(())
    }

    pub fn agi_crisis_action(&mut self, stabilize: bool) -> Result<()> {
        if !self.agi_crisis.active {
            bail!("No active AGI Alignment Crisis.");
        }
        let cost = if stabilize { 2_500.0 } else { 1_000.0 };
        self.charge(cost, "AGI Alignment Containment")?;
        let gain = if stabilize { 18.0 } else { 9.0 };
        self.agi_crisis.alignment_score = (self.agi_crisis.alignment_score + gain).min(100.0);
        if self.agi_crisis.alignment_score >= 80.0 {
            self.agi_crisis.active = false;
            self.agi_crisis.resolved = true;
        }
        Ok(())
    }

    pub fn start_scenario(&mut self, kind: ScenarioKind) -> Result<()> {
        if self.scenario.active.is_some() {
            bail!("A scenario challenge is already in progress.");
        }
        self.scenario.active = Some(kind);
        self.scenario.remaining_seconds = 180.0;
        Ok(())
    }

    pub fn set_branding(
        &mut self,
        company_name: String,
        hq_city: RegionId,
        accent_rgb: [u8; 3],
        emblem: String,
    ) {
        let clean = company_name.trim();
        if !clean.is_empty() {
            self.branding.company_name = clean.to_string();
        }
        self.branding.hq_city = hq_city;
        self.branding.accent_rgb = accent_rgb;
        if !emblem.trim().is_empty() {
            self.branding.emblem = emblem;
        }
        if !self.node(hq_city).owned {
            let node = self.node_mut(hq_city);
            node.owned = true;
            node.racks = node.racks.max(1);
            node.cooling_units = node.cooling_units.max(1);
            node.uplinks = node.uplinks.max(1);
            node.level = node.level.max(1);
            if node.rack_tiers.is_empty() {
                node.rack_tiers.push(1);
                node.rack_specializations
                    .push(RackSpecialization::Inference);
            }
        }
    }

    fn validate(&self) -> Result<()> {
        if !self.credits.is_finite() || self.credits < 0.0 {
            bail!("Save contains an invalid credit balance.");
        }
        if !self.training_seconds.is_finite() || self.training_seconds < 0.0 {
            bail!("Save contains an invalid training timer.");
        }
        if self.nodes.len() != RegionId::ALL.len() {
            bail!("Save does not contain all seven network hubs.");
        }
        for id in RegionId::ALL {
            let matching = self.nodes.iter().filter(|node| node.id == id).count();
            if matching != 1 {
                bail!("Save must contain exactly one state for {id:?}.");
            }
        }
        if !self.node(RegionId::TokyoHq).owned {
            bail!("The Tokyo HQ must remain owned.");
        }
        if self.player_data_center_count() > MAX_DATA_CENTERS_PER_CORP
            || self
                .player_data_centers
                .iter()
                .any(|center| !is_land(center.latitude, center.longitude))
            || self.rivals.iter().any(|rival| {
                rival.hubs.len() > MAX_DATA_CENTERS_PER_CORP
                    || rival.hubs.iter().any(|hub| {
                        let (latitude, longitude) = hub.coordinates();
                        !is_land(latitude, longitude)
                    })
            })
        {
            bail!("Save contains invalid data center locations or corporation limits.");
        }
        if self.nodes.iter().any(|node| {
            node.racks > 100
                || node.rack_tiers.len() != node.racks as usize
                || node.rack_tiers.iter().any(|tier| !(1..=10).contains(tier))
                || node.rack_specializations.len() != node.racks as usize
                || node.asic_fabrication_tier > 5
                || node.cooling_units > 100
                || node.uplinks > 20
                || !(1..=10).contains(&node.rack_tier)
                || !(1..=10).contains(&node.psu_tier)
                || node.backup_banks > 10
                || node.solar_arrays > 10
                || node.wind_turbines > 10
                || node.smr_units > 10
                || node.level > 10
                || (node.owned && node.level == 0)
                || !(1..=4).contains(&node.floor_phase)
                || !(1..=4).contains(&node.redundancy_tier)
                || !(1..=5).contains(&node.interconnect_tier)
                || !(1..=10).contains(&node.fiber_tier)
                || node.security_tier > 5
                || !(node.temperature_c.is_finite() && (0.0..=250.0).contains(&node.temperature_c))
                || !(node.wear.is_finite() && (0.0..=1.0).contains(&node.wear))
                || !(node.incentive_remaining_seconds.is_finite()
                    && (0.0..=180.0).contains(&node.incentive_remaining_seconds))
                || !(node.grid_outage_check_seconds.is_finite()
                    && (0.0..=240.0).contains(&node.grid_outage_check_seconds))
                || !(node.grid_outage_remaining_seconds.is_finite()
                    && (0.0..=60.0).contains(&node.grid_outage_remaining_seconds))
                || !(node.ups_remaining_seconds.is_finite()
                    && (0.0..=1_200.0).contains(&node.ups_remaining_seconds))
                || !(node.ddos_check_seconds.is_finite()
                    && (0.0..=180.0).contains(&node.ddos_check_seconds))
                || !(node.ddos_remaining_seconds.is_finite()
                    && (0.0..=12.0).contains(&node.ddos_remaining_seconds))
                || !(node.predictive_warning_cooldown.is_finite()
                    && (0.0..=30.0).contains(&node.predictive_warning_cooldown))
                || !node.weather_remaining_seconds.is_finite()
                || !(0.0..=180.0).contains(&node.weather_remaining_seconds)
                || !node.weather_check_seconds.is_finite()
                || !(0.0..360.0).contains(&node.weather_check_seconds)
                || !node.weather_delta_c.is_finite()
                || !(0.0..=15.0).contains(&node.weather_delta_c)
        }) {
            bail!("Save contains out-of-range facility data.");
        }
        if !self.research.points.is_finite()
            || self.research.points < 0.0
            || !self.research.points_per_second.is_finite()
            || self.research.points_per_second < 0.0
            || self.research.queue.len() > 3
            || !self.research.progress_points.is_finite()
            || self.research.progress_points < 0.0
            || !self.research.funding.is_finite()
            || !(0.0..=1.0).contains(&self.research.funding)
            || self.research.algorithmic_efficiency_level > 10
            || !self.research.compiler_seconds.is_finite()
            || !(0.0..86_400.0).contains(&self.research.compiler_seconds)
            || !self.research.compiler_efficiency.is_finite()
            || !(1.0..=10_000.0).contains(&self.research.compiler_efficiency)
            || !self.research.espionage_timer.is_finite()
            || !(0.0..600.0).contains(&self.research.espionage_timer)
        {
            bail!("Save contains invalid research progression data.");
        }
        if self.prestige_shards > 1_000_000
            || !self.contract_management.client_satisfaction.is_finite()
            || !(0.0..=100.0).contains(&self.contract_management.client_satisfaction)
            || !self
                .contract_management
                .minimum_reward_per_second
                .is_finite()
            || self.contract_management.minimum_reward_per_second < 0.0
            || !(1..=5).contains(&self.contract_management.maximum_auto_accept_stars)
            || !self.contract_management.inactivity_seconds.is_finite()
            || !(0.0..3_600.0).contains(&self.contract_management.inactivity_seconds)
            || self.contract_management.trophies.len() > TrophyKind::ALL.len()
            || self.consortium_projects.iter().any(|project| {
                project.stage > 3
                    || (project.active && project.completed)
                    || (project.completed && project.stage != 3)
                    || !project.progress.is_finite()
                    || project.progress < 0.0
            })
            || self.staff_management.roster.iter().any(|member| {
                member.id == 0
                    || !(1..=10).contains(&member.level)
                    || !member.morale.is_finite()
                    || !(0.0..=100.0).contains(&member.morale)
                    || !member.burnout.is_finite()
                    || !(0.0..=100.0).contains(&member.burnout)
                    || member
                        .assigned_region
                        .is_some_and(|region| !self.node(region).owned)
            })
            || self
                .staff_management
                .roster
                .iter()
                .enumerate()
                .any(|(index, member)| {
                    self.staff_management.roster[..index]
                        .iter()
                        .any(|previous| previous.id == member.id)
                })
            || self.staff_management.candidates.len() > 5
            || self.staff_management.candidates.iter().any(|candidate| {
                candidate.member.id == 0
                    || !candidate.signing_bonus.is_finite()
                    || candidate.signing_bonus < 0.0
            })
            || !self.staff_management.salary_multiplier.is_finite()
            || !(0.75..=2.5).contains(&self.staff_management.salary_multiplier)
            || !self.staff_management.refresh_seconds.is_finite()
            || !(0.0..180.0).contains(&self.staff_management.refresh_seconds)
            || !self.staff_management.academy_seconds.is_finite()
            || !(0.0..600.0).contains(&self.staff_management.academy_seconds)
            || !self.staff_management.auto_recruit_seconds.is_finite()
            || self.staff_management.auto_recruit_seconds < 0.0
            || !self.staff_management.strike_check_seconds.is_finite()
            || !(0.0..60.0).contains(&self.staff_management.strike_check_seconds)
            || !self.staff_management.strike_remaining_seconds.is_finite()
            || !(0.0..=45.0).contains(&self.staff_management.strike_remaining_seconds)
            || self
                .contract_offers
                .iter()
                .chain(self.active_contract.iter())
                .any(|contract| {
                    !contract.required_tflops.is_finite()
                        || contract.required_tflops < 0.0
                        || !contract.minimum_uptime.is_finite()
                        || !(0.0..=100.0).contains(&contract.minimum_uptime)
                        || !contract.maximum_latency_ms.is_finite()
                        || contract.maximum_latency_ms < 0.0
                        || !contract.required_seconds.is_finite()
                        || contract.required_seconds <= 0.0
                        || !contract.time_limit_seconds.is_finite()
                        || contract.time_limit_seconds <= 0.0
                        || !contract.progress_seconds.is_finite()
                        || contract.progress_seconds < 0.0
                        || !contract.credits_reward.is_finite()
                        || contract.credits_reward < 0.0
                        || !(1..=5).contains(&contract.difficulty_stars)
                        || !contract.retainer_cycle_seconds.is_finite()
                        || contract.retainer_cycle_seconds <= 0.0
                        || !contract.breach_penalty_credits.is_finite()
                        || contract.breach_penalty_credits < 0.0
                        || !contract.breach_cooldown_seconds.is_finite()
                        || contract.breach_cooldown_seconds < 0.0
                })
            || self.rivals.iter().any(|rival| {
                !rival.valuation.is_finite()
                    || rival.valuation < 0.0
                    || !rival.growth_per_second.is_finite()
                    || rival.growth_per_second < 0.0
                    || !rival.api_price.is_finite()
                    || !(1.0..=200.0).contains(&rival.api_price)
                    || !rival.revenue_per_second.is_finite()
                    || rival.revenue_per_second < 0.0
                    || !rival.cash.is_finite()
                    || rival.cash < 0.0
                    || !rival.next_expansion_seconds.is_finite()
                    || rival.next_expansion_seconds < 0.0
                    || !rival.next_release_seconds.is_finite()
                    || rival.next_release_seconds < 0.0
                    || !rival.outage_check_seconds.is_finite()
                    || !(0.0..=240.0).contains(&rival.outage_check_seconds)
                    || !rival.outage_remaining_seconds.is_finite()
                    || !(0.0..=60.0).contains(&rival.outage_remaining_seconds)
                    || rival.hubs.iter().any(|hub| {
                        hub.racks > 100
                            || !(1..=10).contains(&hub.level)
                            || !hub.compute_tflops.is_finite()
                            || hub.compute_tflops < 0.0
                    })
            })
            || !self.market.api_price.is_finite()
            || !(1.0..=200.0).contains(&self.market.api_price)
            || self.market.headlines.len() > 100
            || self.market.market_contracts.len() > 20
            || self.market.valuation_history.len() > 120
            || self.market.valuation_history.iter().any(|snapshot| {
                !snapshot.player.is_finite()
                    || snapshot.player < 0.0
                    || snapshot
                        .rivals
                        .iter()
                        .any(|valuation| !valuation.is_finite() || *valuation < 0.0)
            })
            || self
                .market
                .headlines
                .iter()
                .any(|headline| !headline.seconds_ago.is_finite() || headline.seconds_ago < 0.0)
            || self.market.market_contracts.iter().any(|contract| {
                !contract.payout.is_finite()
                    || contract.payout < 0.0
                    || !contract.compute_required.is_finite()
                    || contract.compute_required < 0.0
                    || !contract.max_latency_ms.is_finite()
                    || !contract.remaining_seconds.is_finite()
                    || !contract.bid_amount.is_finite()
                    || !contract.progress_seconds.is_finite()
            })
            || !self.market.elapsed_seconds.is_finite()
            || !self.market.history_timer.is_finite()
            || !(0.0..10.0).contains(&self.market.history_timer)
            || !self.market.price_war_timer.is_finite()
            || !(0.0..30.0).contains(&self.market.price_war_timer)
            || !self.market.gpu_shortage_check_seconds.is_finite()
            || !(0.0..480.0).contains(&self.market.gpu_shortage_check_seconds)
            || !self.market.chip_auction_remaining_seconds.is_finite()
            || !(0.0..=90.0).contains(&self.market.chip_auction_remaining_seconds)
            || self
                .market
                .chip_auction_rival
                .is_some_and(|index| index >= self.rivals.len())
            || !self.market.poach_check_seconds.is_finite()
            || !(0.0..240.0).contains(&self.market.poach_check_seconds)
            || !self.market.pr_demand_bonus.is_finite()
            || !(0.0..=1.0).contains(&self.market.pr_demand_bonus)
            || !self.market.buyback_compute_bonus.is_finite()
            || !(0.0..=1.0).contains(&self.market.buyback_compute_bonus)
            || !self.market.gpu_shortage_remaining_seconds.is_finite()
            || !(0.0..=120.0).contains(&self.market.gpu_shortage_remaining_seconds)
            || !self.market.outage_demand_remaining_seconds.is_finite()
            || !(0.0..=45.0).contains(&self.market.outage_demand_remaining_seconds)
            || !self.market.pr_campaign_remaining_seconds.is_finite()
            || !(0.0..=120.0).contains(&self.market.pr_campaign_remaining_seconds)
            || !self.market.buyback_remaining_seconds.is_finite()
            || !(0.0..=120.0).contains(&self.market.buyback_remaining_seconds)
            || self.market.investments.iter().any(|investment| {
                !investment.amount.is_finite()
                    || investment.amount < 0.0
                    || investment.rival_index >= self.rivals.len()
            })
            || self.market.alliance.as_ref().is_some_and(|alliance| {
                alliance.rival_index >= self.rivals.len()
                    || !alliance.compute_tflops.is_finite()
                    || alliance.compute_tflops < 0.0
                    || !alliance.remaining_seconds.is_finite()
                    || !(0.0..=120.0).contains(&alliance.remaining_seconds)
            })
            || self.market.joint_venture.as_ref().is_some_and(|venture| {
                venture.rival_index >= self.rivals.len()
                    || !venture.remaining_seconds.is_finite()
                    || !(0.0..=180.0).contains(&venture.remaining_seconds)
            })
            || self.market.pending_poach.as_ref().is_some_and(|offer| {
                offer.rival_index >= self.rivals.len()
                    || !offer.salary_offer.is_finite()
                    || offer.salary_offer < 0.0
                    || !offer.remaining_seconds.is_finite()
                    || !(0.0..=45.0).contains(&offer.remaining_seconds)
            })
        {
            bail!("Save contains invalid progression data.");
        }
        if self.event_rng_state == 0 || self.subsea_cables.len() > 21 {
            bail!("Save contains invalid hardware network state.");
        }
        for (index, cable) in self.subsea_cables.iter().enumerate() {
            if cable.source == cable.destination
                || !self.node(cable.source).owned
                || !self.node(cable.destination).owned
                || self.subsea_cables[..index].iter().any(|previous| {
                    (previous.source == cable.source && previous.destination == cable.destination)
                        || (previous.source == cable.destination
                            && previous.destination == cable.source)
                })
            {
                bail!("Save contains an invalid or duplicate private subsea cable.");
            }
        }
        self.model_lab.validate()?;
        Ok(())
    }

    fn node_mut(&mut self, id: RegionId) -> &mut FacilityNode {
        self.nodes
            .iter_mut()
            .find(|node| node.id == id)
            .expect("all configured hubs must have a state")
    }
}

impl Default for Simulation {
    fn default() -> Self {
        Self::new()
    }
}

fn save_path() -> Result<PathBuf> {
    Ok(crate::config::app_data_dir()?.join("save.json"))
}

fn save_slot_path(slot: u8) -> Result<PathBuf> {
    let slot = slot.clamp(1, 3);
    Ok(crate::config::app_data_dir()?.join(format!("save_{slot}.json")))
}

fn migrate_legacy_hardware(simulation: &mut Simulation) {
    for node in &mut simulation.nodes {
        if node.rack_tiers.is_empty() && node.racks > 0 {
            node.rack_tiers = vec![node.rack_tier.clamp(1, 10); node.racks as usize];
        }
        node.rack_specializations
            .resize(node.racks as usize, node.rack_specialization);
        node.rack_specializations.truncate(node.racks as usize);
        node.rack_tier = node.rack_tiers.iter().copied().max().unwrap_or(1);
        if node.owned {
            node.level = node.level.max(node.rack_tier).clamp(1, 10);
        }
    }
}

fn migrate_legacy_staff(simulation: &mut Simulation) {
    if simulation.staff_management.roster.is_empty() {
        for (kind, count) in &simulation.staff {
            for _ in 0..*count {
                let id = simulation.staff_management.next_member_id;
                simulation.staff_management.next_member_id = id.saturating_add(1);
                simulation.staff_management.roster.push(StaffMember {
                    id,
                    name: format!("{} {}", kind.name(), id),
                    kind: *kind,
                    perk: perk_for_staff(*kind),
                    ..StaffMember::default()
                });
            }
        }
    }
    if let Some(max_id) = simulation
        .staff_management
        .roster
        .iter()
        .map(|member| member.id)
        .max()
    {
        simulation.staff_management.next_member_id = simulation
            .staff_management
            .next_member_id
            .max(max_id.saturating_add(1));
    }
}

fn migrate_legacy_market(simulation: &mut Simulation) {
    let templates = initial_rivals();
    for rival in &mut simulation.rivals {
        if let Some(template) = templates
            .iter()
            .find(|template| template.name == rival.name)
        {
            if rival.logo == "?" {
                rival.logo.clone_from(&template.logo);
                rival.color = template.color;
                rival.headquarters = template.headquarters;
                rival.strategy = template.strategy;
                rival.api_price = template.api_price;
            }
            if rival.hubs.is_empty() {
                rival.hubs.clone_from(&template.hubs);
            }
            if rival.models.is_empty() {
                rival.models.clone_from(&template.models);
            }
            if rival.cash <= 0.0 {
                rival.cash = rival.valuation * 0.25;
            }
            if rival.next_expansion_seconds <= 0.0 {
                rival.next_expansion_seconds = template.next_expansion_seconds;
            }
            if rival.next_release_seconds <= 0.0 {
                rival.next_release_seconds = template.next_release_seconds;
            }
            if rival.release_count == 0 {
                rival.release_count = rival.models.len() as u32;
            }
        }
    }
    for template in templates {
        if simulation
            .rivals
            .iter()
            .all(|rival| rival.name != template.name)
        {
            simulation.rivals.push(template);
        }
    }
}

fn renewable_count(node: &FacilityNode, kind: RenewableKind) -> u8 {
    match kind {
        RenewableKind::SolarArray => node.solar_arrays,
        RenewableKind::WindTurbine => node.wind_turbines,
        RenewableKind::SmallModularReactor => node.smr_units,
    }
}

fn building_name(kind: BuildingKind) -> &'static str {
    match kind {
        BuildingKind::GpuRack => "GPU rack",
        BuildingKind::CoolingUnit => "cooling unit",
        BuildingKind::Uplink => "network uplink",
    }
}

fn great_circle_distance_km(
    longitude_a: f32,
    latitude_a: f32,
    longitude_b: f32,
    latitude_b: f32,
) -> f32 {
    let lat_a = latitude_a.to_radians();
    let lat_b = latitude_b.to_radians();
    let delta_lat = (latitude_b - latitude_a).to_radians();
    let delta_lon = (longitude_b - longitude_a).to_radians();
    let haversine = (delta_lat * 0.5).sin().powi(2)
        + lat_a.cos() * lat_b.cos() * (delta_lon * 0.5).sin().powi(2);
    6_371.0 * 2.0 * haversine.sqrt().atan2((1.0 - haversine).max(0.0).sqrt())
}

fn generate_contracts(cycle: u32, satisfaction: f32) -> Vec<Contract> {
    ContractCategory::ALL
        .into_iter()
        .enumerate()
        .map(|(index, category)| {
            let tier = (index + cycle as usize) % 3;
            let kind = if category == ContractCategory::DedicatedTraining {
                ContractKind::Training
            } else {
                ContractKind::Inference
            };
            let required_tech = if category == ContractCategory::GovernmentDefense && cycle >= 2 {
                Some(TechKind::IndustrialEspionageDefense)
            } else if cycle >= 3 && tier == 2 {
                Some(match cycle % 3 {
                    0 => TechKind::OpticalInterconnects,
                    1 => TechKind::SparseActivation,
                    _ => TechKind::NextGenerationGpus,
                })
            } else {
                None
            };
            let emergency = category == ContractCategory::RealTimeGaming;
            let recurring = category == ContractCategory::MedicalResearch;
            let satisfaction_bonus = 0.75 + satisfaction.clamp(0.0, 100.0) / 200.0;
            let stars = (tier + 1 + (satisfaction / 35.0) as usize).clamp(1, 5) as u8;
            let required_tflops = if emergency {
                200.0
            } else {
                [18.0, 32.0, 45.0][tier]
            };
            let credits_reward = if emergency {
                500_000.0
            } else {
                [1_500.0, 4_000.0, 9_000.0][tier] * f64::from(satisfaction_bonus)
            };
            Contract {
                kind,
                category,
                required_tflops,
                minimum_uptime: [70.0, 85.0, 95.0][tier],
                maximum_latency_ms: [90.0, 55.0, 30.0][tier],
                required_seconds: if emergency {
                    30.0
                } else {
                    [15.0, 30.0, 45.0][tier]
                },
                time_limit_seconds: if emergency {
                    45.0
                } else if recurring {
                    90.0
                } else {
                    [60.0, 120.0, 180.0][tier]
                },
                progress_seconds: 0.0,
                credits_reward,
                reputation_reward: if emergency { 100 } else { [15, 35, 70][tier] },
                required_tech,
                required_region: match category {
                    ContractCategory::MedicalResearch => Some(RegionId::Europe),
                    ContractCategory::RealTimeGaming => Some(RegionId::EastAsia),
                    _ => None,
                },
                difficulty_stars: stars,
                recurring,
                emergency,
                retainer_cycle_seconds: 60.0,
                breach_penalty_credits: credits_reward * f64::from(stars) * 0.05,
                breach_cooldown_seconds: 0.0,
            }
        })
        .collect()
}

fn initial_contracts() -> Vec<Contract> {
    generate_contracts(0, 50.0)
}

fn initial_projects() -> Vec<ConsortiumProject> {
    ProjectKind::ALL
        .into_iter()
        .map(|kind| ConsortiumProject {
            kind,
            ..ConsortiumProject::default()
        })
        .collect()
}

fn initial_staff_candidates() -> Vec<StaffCandidate> {
    [
        (
            "Akari Sato",
            StaffKind::ThermalEngineer,
            StaffRarity::Senior,
            StaffPerk::LiquidCoolingGuru,
        ),
        (
            "Nia Okafor",
            StaffKind::ResearchScientist,
            StaffRarity::Staff,
            StaffPerk::PrAce,
        ),
        (
            "Luca Weber",
            StaffKind::SiteReliabilityEngineer,
            StaffRarity::Principal,
            StaffPerk::SecuritySpecialist,
        ),
        (
            "Mina Rahman",
            StaffKind::Negotiator,
            StaffRarity::Legend,
            StaffPerk::ContractNegotiator,
        ),
        (
            "Jin Park",
            StaffKind::SecurityOps,
            StaffRarity::Senior,
            StaffPerk::SecuritySpecialist,
        ),
    ]
    .into_iter()
    .enumerate()
    .map(|(index, (name, kind, rarity, perk))| StaffCandidate {
        member: StaffMember {
            id: 10_000 + index as u64,
            name: name.to_owned(),
            kind,
            rarity,
            perk,
            ..StaffMember::default()
        },
        signing_bonus: kind.base_cost() * rarity.salary_multiplier(),
    })
    .collect()
}

fn generate_staff_candidates(rng_state: &mut u64, next_id: &mut u64) -> Vec<StaffCandidate> {
    const NAMES: [&str; 12] = [
        "Ari Chen",
        "Samira Haddad",
        "Mateo Silva",
        "Elliot Brooks",
        "Priya Nair",
        "Noah Kim",
        "Amara Diallo",
        "Leo Fischer",
        "Yuki Tanaka",
        "Ines Costa",
        "Omar Farouk",
        "Maya Patel",
    ];
    (0..5)
        .map(|_| {
            let kind_index = (random_unit(rng_state) * StaffKind::ALL.len() as f32) as usize;
            let kind = StaffKind::ALL[kind_index.min(StaffKind::ALL.len() - 1)];
            let rarity_roll = random_unit(rng_state);
            let rarity = if rarity_roll > 0.98 {
                StaffRarity::Legend
            } else if rarity_roll > 0.88 {
                StaffRarity::Principal
            } else if rarity_roll > 0.65 {
                StaffRarity::Staff
            } else if rarity_roll > 0.35 {
                StaffRarity::Senior
            } else {
                StaffRarity::Junior
            };
            let name_index = (random_unit(rng_state) * NAMES.len() as f32) as usize;
            let name = NAMES[name_index.min(NAMES.len() - 1)];
            let candidate_id = *next_id;
            *next_id = next_id.saturating_add(1);
            let perk = if random_unit(rng_state) < 0.2 {
                [
                    StaffPerk::LiquidCoolingGuru,
                    StaffPerk::ChipWhisperer,
                    StaffPerk::PrAce,
                    StaffPerk::ContractNegotiator,
                    StaffPerk::SecuritySpecialist,
                ][(random_unit(rng_state) * 5.0) as usize]
            } else {
                perk_for_staff(kind)
            };
            StaffCandidate {
                member: StaffMember {
                    id: candidate_id,
                    name: name.to_owned(),
                    kind,
                    rarity,
                    perk,
                    ..StaffMember::default()
                },
                signing_bonus: kind.base_cost() * rarity.salary_multiplier(),
            }
        })
        .collect()
}

fn perk_for_staff(staff: StaffKind) -> StaffPerk {
    match staff {
        StaffKind::ThermalEngineer => StaffPerk::LiquidCoolingGuru,
        StaffKind::PowerAnalyst => StaffPerk::ChipWhisperer,
        StaffKind::Negotiator => StaffPerk::ContractNegotiator,
        StaffKind::SecurityOps | StaffKind::SiteReliabilityEngineer => {
            StaffPerk::SecuritySpecialist
        }
        StaffKind::MaintenanceCrew => StaffPerk::ChipWhisperer,
        StaffKind::ResearchScientist => StaffPerk::PrAce,
    }
}

fn rarity_rank(rarity: StaffRarity) -> u8 {
    match rarity {
        StaffRarity::Junior => 0,
        StaffRarity::Senior => 1,
        StaffRarity::Staff => 2,
        StaffRarity::Principal => 3,
        StaffRarity::Legend => 4,
    }
}

fn initial_rivals() -> Vec<Rival> {
    [
        (
            "NovaAI",
            "N",
            [239, 68, 68],
            RegionId::NorthAmerica,
            RivalStrategy::Aggressive,
            125_000.0,
            0.00022,
            19.0,
            1_410,
        ),
        (
            "Helios Compute",
            "H",
            [251, 191, 36],
            RegionId::Europe,
            RivalStrategy::Eco,
            175_000.0,
            0.00016,
            16.0,
            1_320,
        ),
        (
            "OpenMind",
            "O",
            [34, 211, 238],
            RegionId::EastAsia,
            RivalStrategy::OpenSource,
            95_000.0,
            0.00028,
            8.0,
            1_520,
        ),
        (
            "Aegis Labs",
            "A",
            [167, 139, 250],
            RegionId::Africa,
            RivalStrategy::SafetyFirst,
            210_000.0,
            0.00012,
            24.0,
            1_380,
        ),
        (
            "Meridian Enterprise",
            "M",
            [74, 222, 128],
            RegionId::SouthAmerica,
            RivalStrategy::Enterprise,
            140_000.0,
            0.00018,
            28.0,
            1_460,
        ),
        (
            "Kestrel Networks",
            "K",
            [244, 114, 182],
            RegionId::Oceania,
            RivalStrategy::Aggressive,
            80_000.0,
            0.00032,
            12.0,
            1_260,
        ),
        (
            "Atlas Cloud",
            "A",
            [96, 165, 250],
            RegionId::NorthAmerica,
            RivalStrategy::Aggressive,
            118_000.0,
            0.00023,
            17.0,
            1_455,
        ),
        (
            "VectorMind",
            "V",
            [45, 212, 191],
            RegionId::Europe,
            RivalStrategy::OpenSource,
            102_000.0,
            0.00025,
            7.0,
            1_495,
        ),
        (
            "TerraCompute",
            "T",
            [163, 230, 53],
            RegionId::Africa,
            RivalStrategy::Eco,
            132_000.0,
            0.00018,
            14.0,
            1_365,
        ),
        (
            "Pacific Intelligence",
            "P",
            [129, 140, 248],
            RegionId::EastAsia,
            RivalStrategy::SafetyFirst,
            195_000.0,
            0.00013,
            23.0,
            1_475,
        ),
    ]
    .into_iter()
    .map(
        |(name, logo, color, hq, strategy, valuation, growth, api_price, elo)| {
            let (latitude, longitude) = match name {
                "Atlas Cloud" => (40.7829, -73.9654),
                "VectorMind" => (51.5072, -0.1276),
                "TerraCompute" => (-1.2921, 36.8219),
                "Pacific Intelligence" => (37.5665, 126.9780),
                _ => (
                    f64::from(hq.spec().latitude),
                    f64::from(hq.spec().longitude),
                ),
            };
            Rival {
                name: name.to_owned(),
                logo: logo.to_owned(),
                color,
                headquarters: hq,
                strategy,
                valuation,
                growth_per_second: growth,
                hubs: vec![RivalHub {
                    region: hq,
                    racks: if strategy == RivalStrategy::Enterprise {
                        3
                    } else {
                        2
                    },
                    level: 2,
                    compute_tflops: if strategy == RivalStrategy::Enterprise {
                        160.0
                    } else {
                        110.0
                    },
                    operational: true,
                    latitude: Some(latitude),
                    longitude: Some(longitude),
                }],
                models: vec![RivalModel {
                    name: format!("{name} Foundation"),
                    version: "v1.0".to_owned(),
                    elo,
                    open_source: strategy == RivalStrategy::OpenSource,
                }],
                api_price,
                revenue_per_second: 2.0 + f64::from(elo) * 0.015,
                next_expansion_seconds: 45.0 + f32::from(elo % 45),
                next_release_seconds: 70.0 + f32::from(elo % 60),
                outage_check_seconds: 0.0,
                outage_remaining_seconds: 0.0,
                cash: valuation * 0.25,
                talent: 4,
                patents: 2,
                release_count: 1,
                active: true,
                acquisitions: 0,
            }
        },
    )
    .collect()
}

fn initial_contract_auctions() -> Vec<MarketContract> {
    vec![
        MarketContract {
            title: "Continental Model Training Sprint".to_owned(),
            payout: 25_000.0,
            compute_required: 80.0,
            max_latency_ms: 90.0,
            remaining_seconds: 180.0,
            bidder: None,
            bid_amount: 0.0,
            progress_seconds: 0.0,
        },
        MarketContract {
            title: "Global Enterprise Inference".to_owned(),
            payout: 45_000.0,
            compute_required: 150.0,
            max_latency_ms: 55.0,
            remaining_seconds: 240.0,
            bidder: None,
            bid_amount: 0.0,
            progress_seconds: 0.0,
        },
        MarketContract {
            title: "Frontier Consortium Mega-Run".to_owned(),
            payout: 90_000.0,
            compute_required: 300.0,
            max_latency_ms: 35.0,
            remaining_seconds: 300.0,
            bidder: None,
            bid_amount: 0.0,
            progress_seconds: 0.0,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::{
        has_enough_spacing, solar_irradiance, BuildingKind, ModelKind, OverclockProfile,
        PrCampaign, RackSpecialization, RegionId, RenewableKind, ResearchNodeStatus,
        RivalDifficulty, RivalHub, Simulation, StaffKind, TechKind, DATA_CENTER_BUILD_COST,
        MAX_DATA_CENTERS_PER_CORP, MIN_HUB_SEPARATION_KM,
    };

    #[test]
    fn spacing_uses_great_circle_distance_and_player_placement_is_land_only() {
        let tokyo = (35.68, 139.69);
        assert!(!has_enough_spacing(35.7, 139.7, &[tokyo]));
        assert!(has_enough_spacing(
            tokyo.0 + (MIN_HUB_SEPARATION_KM * 1.2 / 6_371.0).to_degrees(),
            tokyo.1,
            &[tokyo]
        ));

        let mut simulation = Simulation::new();
        let starting_credits = simulation.credits;
        assert!(simulation.place_data_center(31.6295, -7.9811).is_ok());
        assert_eq!(
            simulation.credits,
            starting_credits - DATA_CENTER_BUILD_COST
        );
        assert!(
            simulation.place_data_center(0.0, -30.0).is_err(),
            "mid-Atlantic placement must be rejected"
        );
        assert!(
            simulation.place_data_center(35.7, 139.7).is_err(),
            "placement too close to Tokyo must be rejected"
        );

        let mut rival_nearby = Simulation::new();
        rival_nearby.rivals[0].active = true;
        rival_nearby.rivals[0].hubs.push(RivalHub {
            region: RegionId::Europe,
            latitude: Some(48.8566),
            longitude: Some(2.3522),
            ..RivalHub::default()
        });
        let error = rival_nearby
            .place_data_center(48.86, 2.36)
            .expect_err("player placement must respect rival hub spacing");
        assert!(error.to_string().contains("Too close"));

        let mut poor_simulation = Simulation::new();
        poor_simulation.credits = DATA_CENTER_BUILD_COST - 1.0;
        let error = poor_simulation
            .place_data_center(31.6295, -7.9811)
            .expect_err("insufficient cash must prevent construction");
        assert!(error.to_string().contains("requires $500"));
        assert!(poor_simulation.player_data_centers.is_empty());
    }

    #[test]
    fn player_and_each_rival_are_limited_to_ten_data_centers() {
        let mut simulation = Simulation::new();
        simulation.player_data_centers = vec![super::PlayerDataCenter::default(); 9];
        assert_eq!(
            simulation.player_data_center_count(),
            MAX_DATA_CENTERS_PER_CORP
        );
        assert!(simulation.place_data_center(31.6295, -7.9811).is_err());

        simulation.rivals.truncate(2);
        for rival in &mut simulation.rivals {
            rival.hubs = vec![RivalHub::default(); MAX_DATA_CENTERS_PER_CORP];
            rival.cash = 1_000_000.0;
            rival.next_expansion_seconds = 0.0;
        }
        simulation.rivals[1].hubs.pop();
        simulation.tick(1.0);
        assert_eq!(
            simulation.rival_data_center_count(0),
            Some(MAX_DATA_CENTERS_PER_CORP)
        );
        assert_eq!(
            simulation.rival_data_center_count(1),
            Some(MAX_DATA_CENTERS_PER_CORP),
            "one rival reaching its cap must not block another"
        );
    }

    #[test]
    fn solar_cycle_tracks_longitude_and_clouds_reduce_output() {
        let noon = solar_irradiance(0.0, 0.0, 0.0);
        let midnight = solar_irradiance(0.0, 120.0, 0.0);
        let cloudy_noon = solar_irradiance(0.0, 0.0, 15.0);
        assert!((noon - 1.0).abs() < f32::EPSILON);
        assert!(midnight < noon);
        assert!(cloudy_noon < noon);
        assert!(solar_irradiance(90.0, 0.0, 0.0) < noon);
    }

    #[test]
    fn rival_market_expands_releases_models_and_records_history() {
        let mut simulation = Simulation::new();
        assert_eq!(simulation.rivals.len(), 10);
        for _ in 0..120 {
            simulation.tick(1.0);
        }
        assert!(simulation.rivals.iter().any(|rival| rival.hubs.len() > 1));
        assert!(simulation.rivals.iter().any(|rival| rival.models.len() > 1));
        assert!(simulation.market.valuation_history.len() >= 10);
        assert!(!simulation.market.headlines.is_empty());
    }

    #[test]
    fn market_actions_validate_and_apply_effects() {
        let mut simulation = Simulation::new();
        assert!(simulation.set_api_price(f32::NAN).is_err());
        simulation
            .set_api_price(35.0)
            .expect("a valid API price is accepted");
        assert_eq!(simulation.market.api_price, 35.0);
        simulation.set_rival_difficulty(RivalDifficulty::Cutthroat);
        assert_eq!(simulation.market.difficulty, RivalDifficulty::Cutthroat);

        simulation.credits = 100_000.0;
        simulation
            .launch_pr_campaign(PrCampaign::Keynote)
            .expect("funded PR campaign launches");
        assert_eq!(simulation.market.pr_demand_bonus, 0.20);
        simulation
            .start_compute_alliance(0)
            .expect("active rival can lease compute");
        assert!(simulation.market.alliance.is_some());
        simulation
            .start_joint_venture(1)
            .expect("funded consortium venture launches");
        let events = simulation.tick(180.0);
        assert!(events
            .iter()
            .any(|event| matches!(event, super::SimulationEvent::JointVentureCompleted(_))));
        assert_eq!(simulation.reputation, 25);
    }

    #[test]
    fn rival_acquisitions_and_counter_poaching_update_companies() {
        let mut simulation = Simulation::new();
        simulation.credits = 1_000_000.0;
        simulation.rivals[0].valuation = 100.0;
        simulation.rivals[0].cash = 100.0;
        simulation.rivals[0].patents = 5;
        let hub = simulation.rivals[0].hubs[0].region;
        simulation
            .acquire_rival(0)
            .expect("three-times-valuation empire can acquire a rival");
        assert!(!simulation.rivals[0].active);
        assert!(simulation.node(hub).owned);
        assert_eq!(simulation.research.patents_filed, 5);

        let talent_before = simulation.rivals[1].talent;
        simulation
            .counter_poach(1)
            .expect("funded counter-poaching succeeds");
        assert_eq!(simulation.rivals[1].talent, talent_before - 1);
        assert_eq!(simulation.staff_count(StaffKind::ResearchScientist), 1);
    }

    #[test]
    fn gpu_shipment_auction_competes_and_installs_hardware_at_the_bidder_cost() {
        let mut rival_wins = Simulation::new();
        rival_wins.market.chip_auction_remaining_seconds = 46.0;
        rival_wins.market.gpu_shortage_remaining_seconds = 30.0;
        let events = rival_wins.tick(1.0);
        assert!(rival_wins.market.chip_auction_rival.is_some());
        assert!(events
            .iter()
            .any(|event| matches!(event, super::SimulationEvent::RivalWonChipAuction(_))));
        assert!(rival_wins.bid_chip_auction().is_err());

        let mut player_wins = Simulation::new();
        player_wins.credits = 100_000.0;
        player_wins.market.chip_auction_remaining_seconds = 90.0;
        player_wins.market.gpu_shortage_remaining_seconds = 30.0;
        player_wins
            .bid_chip_auction()
            .expect("funded player can secure the shipment");
        assert_eq!(player_wins.node(RegionId::TokyoHq).racks, 2);
        assert_eq!(player_wins.market.chip_auction_remaining_seconds, 0.0);
        assert_eq!(player_wins.market.gpu_shortage_remaining_seconds, 0.0);
    }

    #[test]
    fn market_contract_bid_pays_for_sustained_eligible_service() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("second rack raises Tokyo compute capacity");
        simulation
            .bid_market_contract(0)
            .expect("qualified network can bid on the entry contract");
        let events = simulation.tick(30.0);
        assert!(!events
            .iter()
            .any(|event| matches!(event, super::SimulationEvent::MarketAuctionFailed(_))));
        assert_eq!(simulation.market.market_contracts.len(), 2);
        assert!(simulation.reputation >= 30);
    }

    #[test]
    fn legacy_market_migration_restores_rival_roster_and_metadata() {
        let mut simulation = Simulation::new();
        simulation.rivals.truncate(5);
        simulation.rivals[0].logo = "?".to_owned();
        simulation.rivals[0].hubs.clear();
        simulation.rivals[0].models.clear();
        simulation.rivals[0].release_count = 0;
        super::migrate_legacy_market(&mut simulation);
        assert_eq!(simulation.rivals.len(), 10);
        assert_eq!(simulation.rivals[0].logo, "N");
        assert!(!simulation.rivals[0].hubs.is_empty());
        assert!(!simulation.rivals[0].models.is_empty());
        assert_eq!(simulation.rivals[0].release_count, 1);
    }

    #[test]
    fn cooling_capacity_lowers_rack_temperature() {
        let mut simulation = Simulation::new();
        let initial_temperature = simulation.node(RegionId::TokyoHq).temperature_c;

        simulation.tick(1.0);

        assert!(simulation.node(RegionId::TokyoHq).temperature_c < initial_temperature);
    }

    #[test]
    fn overheated_rack_stops_generating_credits() {
        let mut simulation = Simulation::new();
        let node = simulation
            .nodes
            .iter_mut()
            .find(|node| node.id == RegionId::TokyoHq)
            .expect("Tokyo HQ exists");
        node.temperature_c = 99.9;
        node.racks = 100;
        node.cooling_units = 0;

        simulation.tick(0.1);
        assert!(!simulation.node(RegionId::TokyoHq).operational);
        let credits_after_trip = simulation.credits;
        simulation.tick(1.0);

        assert!(simulation.credits <= credits_after_trip);
    }

    #[test]
    fn new_rack_purchase_earns_reputation_and_uses_credits() {
        let mut simulation = Simulation::new();
        let starting_credits = simulation.credits;

        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("starting balance covers the first rack");

        assert_eq!(simulation.node(RegionId::TokyoHq).racks, 2);
        assert_eq!(simulation.reputation, 5);
        assert!(simulation.credits < starting_credits);
    }

    #[test]
    fn individual_and_bulk_rack_upgrades_change_each_rack_tier() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("second rack fits the initial floor");
        let initial_compute = simulation.node_stats(RegionId::TokyoHq).compute_tflops;

        simulation
            .upgrade_individual_rack(RegionId::TokyoHq, 0)
            .expect("individual rack tier can be upgraded");
        assert_eq!(simulation.node(RegionId::TokyoHq).rack_tiers, vec![2, 1]);
        assert!(simulation.node_stats(RegionId::TokyoHq).compute_tflops > initial_compute);

        simulation
            .upgrade_all_racks(RegionId::TokyoHq)
            .expect("bulk upgrade advances all eligible racks");
        assert_eq!(simulation.node(RegionId::TokyoHq).rack_tiers, vec![3, 2]);
        assert_eq!(simulation.node(RegionId::TokyoHq).level, 3);
    }

    #[test]
    fn renewable_power_cuts_grid_import_and_salvage_refunds_cash() {
        let mut simulation = Simulation::new();
        simulation.credits = 20_000.0;
        let grid_import_before = simulation.node_stats(RegionId::TokyoHq).grid_import_kw;

        simulation
            .build_renewable(RegionId::TokyoHq, RenewableKind::SolarArray)
            .expect("solar array can be installed");
        let grid_import_after = simulation.node_stats(RegionId::TokyoHq).grid_import_kw;
        assert!(grid_import_after < grid_import_before);

        let credits_before_salvage = simulation.credits;
        let refund = simulation
            .decommission(RegionId::TokyoHq, BuildingKind::CoolingUnit)
            .expect("cooling unit can be salvaged");
        assert!(refund > 0.0);
        assert_eq!(simulation.node(RegionId::TokyoHq).cooling_units, 0);
        assert!(simulation.credits > credits_before_salvage);
    }

    #[test]
    fn overclock_breaker_and_backup_power_are_simulated() {
        let mut simulation = Simulation::new();
        simulation.credits = 20_000.0;
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("second rack fits");
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("third rack fits");
        simulation
            .set_overclock(RegionId::TokyoHq, OverclockProfile::Overdrive)
            .expect("overdrive can be selected");
        let events = simulation.tick(0.05);
        assert!(simulation.node(RegionId::TokyoHq).power_tripped);
        assert!(events.iter().any(|event| matches!(
            event,
            super::SimulationEvent::PowerBreakerTrip(RegionId::TokyoHq)
        )));

        let mut backed_up = Simulation::new();
        let node = backed_up
            .nodes
            .iter_mut()
            .find(|node| node.id == RegionId::TokyoHq)
            .expect("Tokyo HQ exists");
        node.backup_banks = 1;
        node.grid_outage_remaining_seconds = 10.0;
        node.ups_remaining_seconds = 120.0;
        backed_up.tick(0.05);
        assert!(backed_up.node(RegionId::TokyoHq).operational);
        assert!(backed_up.node(RegionId::TokyoHq).ups_remaining_seconds < 120.0);
    }

    #[test]
    fn cooling_balance_and_specialization_apply_to_hub_output() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation
            .set_overclock(RegionId::TokyoHq, OverclockProfile::Overdrive)
            .expect("overdrive can be selected");
        let added = simulation
            .auto_balance_cooling(RegionId::TokyoHq)
            .expect("cooling balance builds the required capacity");
        assert!(added > 0);

        let inference_tps = simulation.node_stats(RegionId::TokyoHq).tokens_per_second;
        simulation
            .set_rack_specialization(RegionId::TokyoHq, RackSpecialization::Storage)
            .expect("racks can be specialized for storage");
        assert!(simulation.node_stats(RegionId::TokyoHq).tokens_per_second < inference_tps);
    }

    #[test]
    fn private_cables_reduce_latency_and_route_requests_to_healthy_hubs() {
        let mut simulation = Simulation::new();
        simulation.credits = 1_000_000.0;
        simulation.reputation = 100;
        simulation
            .unlock(RegionId::Europe)
            .expect("qualified empire can unlock Europe");
        simulation
            .build(RegionId::Europe, BuildingKind::GpuRack)
            .expect("Europe rack can be commissioned");
        let latency_before = simulation.latency_ms();

        simulation
            .build_subsea_cable(RegionId::TokyoHq, RegionId::Europe)
            .expect("owned hubs can be linked");
        assert!(simulation.latency_ms() < latency_before);
        assert_eq!(
            simulation.route_inference_request(RegionId::Europe),
            Some(RegionId::Europe)
        );
        assert!(simulation
            .build_subsea_cable(RegionId::Europe, RegionId::TokyoHq)
            .is_err());
    }

    #[test]
    fn campus_expansion_unlocks_rack_slots_and_incentives_discount_builds() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        for _ in 0..2 {
            simulation
                .build(RegionId::TokyoHq, BuildingKind::GpuRack)
                .expect("initial campus rack slots are available");
        }
        assert!(simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .is_err());
        simulation
            .expand_floor(RegionId::TokyoHq)
            .expect("campus expansion increases rack slots");
        simulation
            .activate_regional_incentive(RegionId::TokyoHq)
            .expect("regional build deal can be activated");
        let discounted_cost = simulation.build_cost(RegionId::TokyoHq, BuildingKind::GpuRack);
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("discounted rack build fits the expanded floor");
        assert_eq!(simulation.node(RegionId::TokyoHq).racks, 4);
        assert_eq!(
            simulation
                .node(RegionId::TokyoHq)
                .incentive_remaining_seconds,
            180.0
        );
        assert!(discounted_cost > 0.0);
    }

    #[test]
    fn legacy_saves_migrate_rack_vectors_and_default_hardware() {
        let mut value = serde_json::to_value(Simulation::new()).expect("serialize simulation");
        let object = value.as_object_mut().expect("simulation object");
        object.remove("subsea_cables");
        object.remove("event_rng_state");
        let nodes = object
            .get_mut("nodes")
            .and_then(serde_json::Value::as_array_mut)
            .expect("node list");
        for node in nodes {
            let node = node.as_object_mut().expect("node object");
            for field in [
                "rack_tier",
                "rack_tiers",
                "asic_fabrication_tier",
                "rack_specialization",
                "rack_specializations",
                "psu_tier",
                "backup_banks",
                "solar_arrays",
                "wind_turbines",
                "smr_units",
                "cooling_tier",
                "overclock",
                "wear",
                "floor_phase",
                "redundancy_tier",
                "interconnect_tier",
                "fiber_tier",
                "security_tier",
                "incentive_remaining_seconds",
                "grid_outage_check_seconds",
                "grid_outage_remaining_seconds",
                "ups_remaining_seconds",
                "power_tripped",
                "ddos_check_seconds",
                "ddos_remaining_seconds",
                "weather_remaining_seconds",
                "weather_check_seconds",
                "weather_delta_c",
            ] {
                node.remove(field);
            }
        }
        let mut restored: Simulation =
            serde_json::from_value(value).expect("legacy hardware fields have defaults");
        super::migrate_legacy_hardware(&mut restored);
        restored.validate().expect("migrated save validates");
        assert_eq!(restored.node(RegionId::TokyoHq).rack_tiers, vec![1]);
        assert_eq!(
            restored.node(RegionId::TokyoHq).rack_specializations,
            vec![super::RackSpecialization::Inference]
        );
        assert_eq!(restored.node(RegionId::TokyoHq).psu_tier, 1);
        assert_eq!(
            restored.node(RegionId::TokyoHq).weather_remaining_seconds,
            0.0
        );
        assert_eq!(restored.node(RegionId::TokyoHq).weather_delta_c, 0.0);
    }

    #[test]
    fn individual_rack_specialization_changes_only_selected_rack() {
        let mut simulation = Simulation::new();
        simulation.credits = 10_000.0;
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("second rack can be built");

        simulation
            .set_individual_rack_specialization(
                RegionId::TokyoHq,
                1,
                super::RackSpecialization::Training,
            )
            .expect("second rack can be specialized");

        assert_eq!(
            simulation.node(RegionId::TokyoHq).rack_specializations,
            vec![
                super::RackSpecialization::Inference,
                super::RackSpecialization::Training
            ]
        );
        assert!(simulation.credits < 10_000.0);
    }

    #[test]
    fn locked_hub_requires_credits_and_reputation_before_unlock() {
        let mut simulation = Simulation::new();
        assert!(simulation.unlock(RegionId::Europe).is_err());

        simulation.credits = 10_000.0;
        simulation.reputation = 25;
        simulation
            .unlock(RegionId::Europe)
            .expect("qualified empire can unlock Europe");

        assert!(simulation.node(RegionId::Europe).owned);
        assert_eq!(simulation.node(RegionId::Europe).uplinks, 1);
    }

    #[test]
    fn qualified_contract_rewards_credits_and_reputation() {
        let mut simulation = Simulation::new();
        simulation
            .accept_contract(0)
            .expect("first contract can be accepted");
        for _ in 0..15 {
            simulation.tick(1.0);
        }

        assert!(simulation.active_contract.is_none());
        assert!(simulation.credits > 1_000.0);
        assert!(simulation.reputation > 0);
    }

    #[test]
    fn contract_region_gate_blocks_acceptance_until_hub_is_owned() {
        let mut simulation = Simulation::new();
        simulation.contract_offers[0].required_region = Some(RegionId::Europe);
        assert!(simulation.accept_contract(0).is_err());

        simulation.credits = 10_000.0;
        simulation.reputation = 25;
        simulation
            .unlock(RegionId::Europe)
            .expect("qualified empire unlocks the gated region");
        simulation
            .accept_contract(0)
            .expect("contract is available after owning the required hub");
    }

    #[test]
    fn auto_accept_filters_offers_and_grants_require_reputation() {
        let mut simulation = Simulation::new();
        assert!(simulation.claim_black_box_grant().is_err());
        simulation.reputation = 500;
        let credits_before = simulation.credits;
        let reward = simulation
            .claim_black_box_grant()
            .expect("reputation unlocks the grant");
        assert_eq!(reward, 20_000.0);
        assert_eq!(simulation.credits, credits_before + reward);

        simulation
            .configure_contract_auto_accept(true, 0.0, 5)
            .expect("valid auto-accept filters save");
        let events = simulation.tick(1.0 / 60.0);
        assert!(simulation.active_contract.is_some());
        assert!(events
            .iter()
            .any(|event| matches!(event, super::SimulationEvent::ContractAutoAccepted(_))));
    }

    #[test]
    fn staff_controls_manage_hires_assignments_and_severance() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation
            .hire_staff(StaffKind::ThermalEngineer)
            .expect("direct hire succeeds");
        let member_id = simulation.staff_management.roster[0].id;
        simulation
            .assign_staff(member_id, Some(RegionId::TokyoHq))
            .expect("staff can be assigned to an owned hub");
        simulation
            .assign_executive(
                member_id,
                Some(super::ExecutiveRole::ChiefTechnologyOfficer),
            )
            .expect("staff can fill a C-suite role");
        simulation
            .set_staff_salary_multiplier(1.5)
            .expect("valid salary multiplier is accepted");
        simulation.set_staff_academy(true);
        simulation.set_staff_auto_recruit(true);
        simulation.set_staff_crunch(true);
        assert!(simulation
            .assign_staff(member_id, Some(RegionId::Europe))
            .is_err());

        simulation
            .lay_off_staff(member_id)
            .expect("funded severance removes the specialist");
        assert!(simulation.staff_management.roster.is_empty());
        assert_eq!(simulation.staff_count(StaffKind::ThermalEngineer), 0);
    }

    #[test]
    fn consortium_megaproject_advances_and_pays_completion_reward() {
        let mut simulation = Simulation::new();
        simulation.credits = 1_000_000.0;
        simulation.reputation = 25;
        simulation
            .start_consortium_project(super::ProjectKind::GlobalWeatherTwin)
            .expect("qualified empire can fund the first project");
        let mut events = Vec::new();
        simulation.tick_consortium(
            1.0,
            super::ProjectKind::GlobalWeatherTwin.compute_requirement(),
            &mut events,
        );

        let project = simulation
            .consortium_projects
            .iter()
            .find(|project| project.kind == super::ProjectKind::GlobalWeatherTwin)
            .expect("project remains in the registry");
        assert!(project.completed);
        assert!(events.iter().any(|event| matches!(
            event,
            super::SimulationEvent::ConsortiumProjectCompleted(
                super::ProjectKind::GlobalWeatherTwin,
                _
            )
        )));
        assert!(simulation.reputation >= 75);
    }

    #[test]
    fn legacy_staff_counts_migrate_into_roster_without_changing_effect_counts() {
        let mut simulation = Simulation::new();
        simulation.staff = vec![
            (StaffKind::ThermalEngineer, 2),
            (StaffKind::ResearchScientist, 1),
        ];
        super::migrate_legacy_staff(&mut simulation);

        assert_eq!(simulation.staff_management.roster.len(), 3);
        assert_eq!(simulation.staff_count(StaffKind::ThermalEngineer), 2);
        assert_eq!(simulation.staff_count(StaffKind::ResearchScientist), 1);
        assert!(simulation.staff_management.next_member_id > 3);
        simulation
            .validate()
            .expect("migrated staff data validates");
    }

    #[test]
    fn training_uses_compute_and_completes_a_model() {
        let mut simulation = Simulation::new();
        simulation
            .start_training(ModelKind::SmallLanguageModel, 0.75)
            .expect("Tokyo rack has training capacity");
        let events = simulation.tick(120.0);

        assert!(simulation
            .trained_models
            .contains(&ModelKind::SmallLanguageModel));
        assert!(events.iter().any(|event| matches!(
            event,
            super::SimulationEvent::ModelCompleted(ModelKind::SmallLanguageModel)
        )));
    }

    #[test]
    fn upgrades_require_progression_and_staff_cost_scales() {
        let mut simulation = Simulation::new();
        assert!(simulation
            .queue_research(TechKind::LiquidImmersionCooling)
            .is_err());
        simulation.reputation = 15;
        simulation.credits = 10_000.0;
        simulation
            .queue_research(TechKind::LiquidImmersionCooling)
            .expect("qualified empire can queue cooling research");
        simulation.research.points = TechKind::LiquidImmersionCooling.research_cost();
        simulation.tick(1.0 / 60.0);
        let first_hire = simulation.staff_cost(StaffKind::ThermalEngineer);
        simulation
            .hire_staff(StaffKind::ThermalEngineer)
            .expect("credits cover first engineer");

        assert!(simulation.staff_cost(StaffKind::ThermalEngineer) > first_hire);
        assert!(simulation.tech_is_unlocked(TechKind::LiquidImmersionCooling));
    }

    #[test]
    fn research_prerequisites_queue_and_algorithmic_boost_work() {
        let mut simulation = Simulation::new();
        simulation.reputation = 500;
        assert_eq!(
            simulation.research_status(TechKind::AlgorithmicEfficiency),
            ResearchNodeStatus::Available
        );
        assert!(simulation.queue_research(TechKind::FlashAttention).is_err());
        simulation
            .queue_research(TechKind::AlgorithmicEfficiency)
            .expect("root technology can be queued");
        simulation.research.points = 100.0;
        let events = simulation.tick(1.0 / 60.0);

        assert!(events.iter().any(|event| matches!(
            event,
            super::SimulationEvent::ResearchCompleted(TechKind::AlgorithmicEfficiency)
        )));
        assert_eq!(
            simulation.research_level(TechKind::AlgorithmicEfficiency),
            1
        );
        simulation
            .queue_research(TechKind::FlashAttention)
            .expect("flash attention prerequisite is complete");
        simulation.research.points = 150.0;
        simulation.tick(1.0 / 60.0);
        assert_eq!(simulation.model_vram_usage_gb(1_000.0), 1_500.0);
    }

    #[test]
    fn research_queue_is_limited_and_funding_doubles_generation() {
        let mut funded = Simulation::new();
        funded.staff.push((StaffKind::ResearchScientist, 1));
        funded.research.funding = 1.0;
        funded.tick(1.0);

        let mut baseline = Simulation::new();
        baseline.staff.push((StaffKind::ResearchScientist, 1));
        baseline.tick(1.0);
        assert!(
            (funded.research.points_per_second / baseline.research.points_per_second - 2.0).abs()
                < 0.01
        );

        let mut queued = Simulation::new();
        queued.reputation = 500;
        queued
            .queue_research(TechKind::NextGenerationGpus)
            .expect("hardware root can be queued");
        queued
            .queue_research(TechKind::ChipletPackaging)
            .expect("technology with a queued prerequisite can be queued");
        queued
            .queue_research(TechKind::OpticalInterconnects)
            .expect("network root can be queued");
        assert!(queued
            .queue_research(TechKind::LiquidImmersionCooling)
            .is_err());
    }

    #[test]
    fn dynamic_load_balance_favors_cooler_owned_hubs() {
        let mut simulation = Simulation::new();
        simulation.credits = 100_000.0;
        simulation.reputation = 100;
        simulation
            .unlock(RegionId::Europe)
            .expect("Europe hub can be unlocked");
        simulation
            .build(RegionId::Europe, BuildingKind::GpuRack)
            .expect("Europe can host a rack");
        simulation
            .unlocked_tech
            .push(TechKind::DynamicLoadBalancing);
        simulation
            .nodes
            .iter_mut()
            .find(|node| node.id == RegionId::TokyoHq)
            .expect("Tokyo HQ exists")
            .temperature_c = 90.0;
        simulation
            .nodes
            .iter_mut()
            .find(|node| node.id == RegionId::Europe)
            .expect("Europe exists")
            .temperature_c = 35.0;

        assert!(
            simulation.node_stats(RegionId::Europe).compute_tflops
                > simulation.node_stats(RegionId::TokyoHq).compute_tflops
        );
    }

    #[test]
    fn cryogenic_research_unlocks_profile_and_elite_contracts_check_tech() {
        let mut simulation = Simulation::new();
        simulation.reputation = 500;
        simulation
            .queue_research(TechKind::LiquidImmersionCooling)
            .expect("cooling root can be queued");
        simulation.research.points = 150.0;
        simulation.tick(1.0 / 60.0);
        simulation
            .queue_research(TechKind::CryogenicCooling)
            .expect("cryo tech can follow immersion");
        simulation.research.points = 500.0;
        simulation.tick(1.0 / 60.0);
        simulation
            .set_overclock(RegionId::TokyoHq, OverclockProfile::Cryogenic)
            .expect("researched cryo profile can be selected");

        simulation.contract_offers[0].required_tech = Some(TechKind::OpticalInterconnects);
        assert!(simulation.accept_contract(0).is_err());
        simulation
            .unlocked_tech
            .push(TechKind::OpticalInterconnects);
        simulation
            .accept_contract(0)
            .expect("required contract technology allows bidding");
    }

    #[test]
    fn prestige_resets_empire_and_preserves_permanent_shards() {
        let mut simulation = Simulation::new();
        simulation.credits = 1_000_000.0;
        simulation
            .build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("can add hardware before prestige");
        let shards = simulation.prestige().expect("valuation qualifies");

        assert_eq!(shards, 1);
        assert_eq!(simulation.prestige_shards, 1);
        assert_eq!(simulation.credits, 1_000.0);
        assert_eq!(simulation.node(RegionId::TokyoHq).racks, 1);
        assert!(!simulation.node(RegionId::Europe).owned);
    }

    #[test]
    fn save_round_trip_preserves_all_facilities() {
        let mut simulation = Simulation::new();
        simulation.credits = 5_432.1;
        simulation.reputation = 20;
        simulation.prestige_shards = 2;
        simulation
            .accept_contract(0)
            .expect("active contract serializes");
        simulation
            .start_training(ModelKind::SmallLanguageModel, 0.25)
            .expect("active model serializes alongside contract");
        simulation
            .queue_research(TechKind::AlgorithmicEfficiency)
            .expect("research queue serializes");
        simulation.research.points = 23.5;
        simulation.research.funding = 0.75;
        let save = super::SaveFile {
            version: super::SAVE_VERSION,
            last_saved_unix_secs: 0,
            simulation,
        };
        let encoded = serde_json::to_vec(&save).expect("serialize save");
        let decoded: super::SaveFile = serde_json::from_slice(&encoded).expect("deserialize save");

        assert_eq!(decoded.simulation.credits, 5_432.1);
        assert!(decoded.simulation.node(RegionId::TokyoHq).owned);
        assert!(!decoded.simulation.node(RegionId::Oceania).owned);
        assert_eq!(decoded.simulation.reputation, 20);
        assert_eq!(decoded.simulation.prestige_shards, 2);
        assert!(decoded.simulation.active_contract.is_some());
        assert!(decoded.simulation.active_training.is_some());
        assert_eq!(decoded.simulation.research.queue.len(), 1);
        assert_eq!(decoded.simulation.research.points, 23.5);
        assert_eq!(decoded.simulation.research.funding, 0.75);
        assert_eq!(decoded.simulation.rivals.len(), 10);
    }

    #[test]
    fn older_save_data_receives_default_progression_systems() {
        let simulation = Simulation::new();
        let mut value = serde_json::to_value(simulation).expect("serialize simulation");
        let fields = value
            .as_object_mut()
            .expect("simulation serializes as an object");
        for field in [
            "prestige_shards",
            "contract_offers",
            "active_contract",
            "contract_cycle",
            "contract_management",
            "consortium_projects",
            "trained_models",
            "active_training",
            "unlocked_tech",
            "staff",
            "staff_management",
            "rivals",
            "model_lab",
            "research",
            "subsea_cables",
        ] {
            fields.remove(field);
        }
        let restored: Simulation =
            serde_json::from_value(value).expect("load save without progression fields");
        assert_eq!(restored.contract_offers.len(), 5);
        assert_eq!(restored.rivals.len(), 10);
        assert_eq!(restored.consortium_projects.len(), 3);
        assert_eq!(restored.contract_management.client_satisfaction, 50.0);
        assert!(!restored.staff_management.candidates.is_empty());
        assert_eq!(restored.research.points, 0.0);
        assert_eq!(restored.research.queue.len(), 0);
    }

    #[test]
    fn legacy_contracts_default_to_no_technology_gate() {
        let mut offer = serde_json::to_value(super::initial_contracts()[0].clone())
            .expect("serialize contract offer");
        offer
            .as_object_mut()
            .expect("contract serializes as an object")
            .remove("required_tech");

        let restored: super::Contract =
            serde_json::from_value(offer).expect("older offer has no gate field");
        assert_eq!(restored.required_tech, None);
    }

    #[test]
    fn save_file_round_trip_reads_and_writes_json() {
        let path = std::env::temp_dir().join(format!(
            "neural-core-save-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock follows UNIX epoch")
                .as_nanos()
        ));
        let mut simulation = Simulation::new();
        simulation.credits = 4_321.0;
        simulation
            .place_data_center(31.6295, -7.9811)
            .expect("place a data center before saving");

        simulation.save_to(&path).expect("write temporary save");
        let loaded = Simulation::load_from(&path).expect("read temporary save");
        std::fs::remove_file(path).expect("remove temporary save");

        assert_eq!(loaded.credits, 4_321.0 - super::DATA_CENTER_BUILD_COST);
        assert_eq!(loaded.node(RegionId::TokyoHq).racks, 1);
        assert_eq!(loaded.player_data_centers.len(), 1);
        assert_eq!(loaded.player_data_centers[0].latitude, 31.6295);
        assert_eq!(loaded.player_data_centers[0].longitude, -7.9811);
    }

    #[test]
    fn loading_legacy_save_migrates_aggregate_staff_to_roster() {
        let path = std::env::temp_dir().join(format!(
            "neural-core-legacy-staff-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock follows UNIX epoch")
                .as_nanos()
        ));
        let mut simulation = Simulation::new();
        simulation.staff = vec![(StaffKind::ThermalEngineer, 2)];
        let save = super::SaveFile {
            version: super::SAVE_VERSION,
            last_saved_unix_secs: 0,
            simulation,
        };
        let mut value = serde_json::to_value(save).expect("serialize legacy save");
        value["simulation"]
            .as_object_mut()
            .expect("simulation serializes as object")
            .remove("staff_management");
        std::fs::write(
            &path,
            serde_json::to_vec(&value).expect("serialize legacy JSON"),
        )
        .expect("write legacy save fixture");

        let loaded = Simulation::load_from(&path).expect("legacy save migrates");
        std::fs::remove_file(path).expect("remove legacy save fixture");

        assert_eq!(loaded.staff_management.roster.len(), 2);
        assert_eq!(loaded.staff_count(StaffKind::ThermalEngineer), 2);
    }
}
