use std::{
    collections::VecDeque,
    f32::consts::TAU,
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const MAX_ANALYTICS_SAMPLES: usize = 600;
pub const DAY_CYCLE_SECONDS: f32 = 240.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoostKind {
    Income2x,
    ZeroHeat,
    InstantCool,
    Training2x,
}

impl BoostKind {
    pub const ALL: [Self; 4] = [
        Self::Income2x,
        Self::ZeroHeat,
        Self::InstantCool,
        Self::Training2x,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Income2x => "2x Income (15m)",
            Self::ZeroHeat => "Zero Heat (5m)",
            Self::InstantCool => "Instant Cool",
            Self::Training2x => "2x Training (10m)",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Income2x => "Doubles all gross inference & contract income for 15 minutes.",
            Self::ZeroHeat => "Suppresses all rack heat generation for 5 minutes.",
            Self::InstantCool => "Immediately cools every owned hub back to ambient temperature.",
            Self::Training2x => "Doubles model training speed for 10 minutes.",
        }
    }

    pub const fn shop_cost(self) -> f64 {
        match self {
            Self::Income2x => 2_500.0,
            Self::ZeroHeat => 1_800.0,
            Self::InstantCool => 900.0,
            Self::Training2x => 2_200.0,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BoostState {
    pub income_2x_charges: u32,
    pub zero_heat_charges: u32,
    pub instant_cool_charges: u32,
    pub training_2x_charges: u32,
    pub income_2x_remaining_secs: f32,
    pub zero_heat_remaining_secs: f32,
    pub training_2x_remaining_secs: f32,
}

impl BoostState {
    pub fn charges(&self, kind: BoostKind) -> u32 {
        match kind {
            BoostKind::Income2x => self.income_2x_charges,
            BoostKind::ZeroHeat => self.zero_heat_charges,
            BoostKind::InstantCool => self.instant_cool_charges,
            BoostKind::Training2x => self.training_2x_charges,
        }
    }

    pub fn add_charge(&mut self, kind: BoostKind, count: u32) {
        let slot = match kind {
            BoostKind::Income2x => &mut self.income_2x_charges,
            BoostKind::ZeroHeat => &mut self.zero_heat_charges,
            BoostKind::InstantCool => &mut self.instant_cool_charges,
            BoostKind::Training2x => &mut self.training_2x_charges,
        };
        *slot = slot.saturating_add(count);
    }

    pub fn consume_charge(&mut self, kind: BoostKind) -> bool {
        let slot = match kind {
            BoostKind::Income2x => &mut self.income_2x_charges,
            BoostKind::ZeroHeat => &mut self.zero_heat_charges,
            BoostKind::InstantCool => &mut self.instant_cool_charges,
            BoostKind::Training2x => &mut self.training_2x_charges,
        };
        if *slot == 0 {
            return false;
        }
        *slot -= 1;
        match kind {
            BoostKind::Income2x => self.income_2x_remaining_secs += 900.0,
            BoostKind::ZeroHeat => self.zero_heat_remaining_secs += 300.0,
            BoostKind::InstantCool => {}
            BoostKind::Training2x => self.training_2x_remaining_secs += 600.0,
        }
        true
    }

    pub fn tick(&mut self, delta_seconds: f32) {
        self.income_2x_remaining_secs = (self.income_2x_remaining_secs - delta_seconds).max(0.0);
        self.zero_heat_remaining_secs = (self.zero_heat_remaining_secs - delta_seconds).max(0.0);
        self.training_2x_remaining_secs =
            (self.training_2x_remaining_secs - delta_seconds).max(0.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacroCycle {
    #[default]
    Normal,
    AiHypeBoom,
    AiWinter,
}

impl MacroCycle {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "Balanced Market",
            Self::AiHypeBoom => "AI Hype Boom",
            Self::AiWinter => "AI Winter",
        }
    }

    pub const fn valuation_multiplier(self) -> f64 {
        match self {
            Self::Normal => 1.0,
            Self::AiHypeBoom => 1.45,
            Self::AiWinter => 0.72,
        }
    }

    pub const fn demand_multiplier(self) -> f64 {
        match self {
            Self::Normal => 1.0,
            Self::AiHypeBoom => 1.30,
            Self::AiWinter => 0.80,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct LoanState {
    pub principal_owed: f64,
    pub total_borrowed: f64,
    pub total_interest_paid: f64,
}

impl LoanState {
    pub fn credit_limit(valuation: f64, reputation: u32) -> f64 {
        (5_000.0 + valuation * 0.25 + f64::from(reputation) * 50.0).min(500_000.0)
    }

    pub fn interest_per_second(&self) -> f64 {
        if self.principal_owed <= 0.0 {
            0.0
        } else {
            self.principal_owed * 0.0018
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct PrestigePerks {
    pub starting_cash_level: u32,
    pub faster_rp_level: u32,
    pub extra_hq_slots_level: u32,
    pub cheaper_racks_level: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrestigePerkKind {
    StartingCash,
    FasterRp,
    ExtraHqSlots,
    CheaperRacks,
}

impl PrestigePerkKind {
    pub const ALL: [Self; 4] = [
        Self::StartingCash,
        Self::FasterRp,
        Self::ExtraHqSlots,
        Self::CheaperRacks,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::StartingCash => "Seed Capital (+25% Starting Cash)",
            Self::FasterRp => "Quantum Labs (+15% Research Speed)",
            Self::ExtraHqSlots => "Modular Bays (+2 Rack Slots / Hub)",
            Self::CheaperRacks => "Foundry Deals (-8% Rack Cost)",
        }
    }

    pub const fn max_level(self) -> u32 {
        match self {
            Self::StartingCash => 8,
            Self::FasterRp => 8,
            Self::ExtraHqSlots => 6,
            Self::CheaperRacks => 6,
        }
    }

    pub fn cost(self, current_level: u32) -> u64 {
        u64::from(current_level + 1)
    }
}

impl PrestigePerks {
    pub fn level(&self, kind: PrestigePerkKind) -> u32 {
        match kind {
            PrestigePerkKind::StartingCash => self.starting_cash_level,
            PrestigePerkKind::FasterRp => self.faster_rp_level,
            PrestigePerkKind::ExtraHqSlots => self.extra_hq_slots_level,
            PrestigePerkKind::CheaperRacks => self.cheaper_racks_level,
        }
    }

    pub fn increment(&mut self, kind: PrestigePerkKind) {
        match kind {
            PrestigePerkKind::StartingCash => self.starting_cash_level += 1,
            PrestigePerkKind::FasterRp => self.faster_rp_level += 1,
            PrestigePerkKind::ExtraHqSlots => self.extra_hq_slots_level += 1,
            PrestigePerkKind::CheaperRacks => self.cheaper_racks_level += 1,
        }
    }

    pub fn starting_cash_multiplier(&self) -> f64 {
        1.0 + f64::from(self.starting_cash_level) * 0.25
    }

    pub fn rp_speed_multiplier(&self) -> f32 {
        1.0 + self.faster_rp_level as f32 * 0.15
    }

    pub fn extra_rack_slots(&self) -> u32 {
        self.extra_hq_slots_level * 2
    }

    pub fn rack_cost_multiplier(&self) -> f64 {
        (1.0 - f64::from(self.cheaper_racks_level) * 0.08).max(0.45)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct StreakState {
    pub last_login_day: u64,
    pub streak_days: u32,
    pub last_reward_claimed: f64,
}

impl StreakState {
    pub fn check_login(&mut self, today_day: u64) -> Option<(u32, f64)> {
        if today_day == 0 || self.last_login_day == today_day {
            return None;
        }
        if self.last_login_day != 0 && today_day == self.last_login_day + 1 {
            self.streak_days = (self.streak_days + 1).min(30);
        } else {
            self.streak_days = 1;
        }
        self.last_login_day = today_day;
        let bonus = 500.0 * f64::from(self.streak_days);
        self.last_reward_claimed = bonus;
        Some((self.streak_days, bonus))
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProfitBreakdown {
    pub api_income: f64,
    pub contract_income: f64,
    pub royalty_income: f64,
    pub green_rebates: f64,
    pub grid_power_cost: f64,
    pub carbon_tax: f64,
    pub payroll_cost: f64,
    pub loan_interest: f64,
    pub net_per_sec: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnalyticsSample {
    pub cash: f64,
    pub net_per_sec: f64,
    pub valuation: f64,
    pub tps: f64,
    pub power_kw: f32,
    pub avg_temp_c: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AnalyticsHistory {
    pub samples: VecDeque<AnalyticsSample>,
    #[serde(skip)]
    accumulator: f32,
}

impl AnalyticsHistory {
    pub fn record(&mut self, delta_seconds: f32, sample: AnalyticsSample) {
        self.accumulator += delta_seconds;
        if self.accumulator < 1.0 && !self.samples.is_empty() {
            return;
        }
        self.accumulator = 0.0;
        if self.samples.len() >= MAX_ANALYTICS_SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AchievementId {
    FirstRack,
    TenRacks,
    TwentyFiveRacks,
    FiftyRacks,
    HundredRacks,
    TwoHubs,
    FourHubs,
    GlobalMonopoly,
    ZeroOutages,
    FirstContract,
    TenContracts,
    FirstModel,
    FiveModels,
    Frontier100T,
    FirstTech,
    TenTechs,
    FirstMillion,
    TenMillion,
    HundredMillion,
    Billionaire,
    PrestigeOne,
    PrestigeThree,
    PrestigeFive,
    GreenGrid,
    NuclearPowered,
    SubseaArchitect,
    DebtFree,
    PromoHunter,
    BoostMaster,
    BlackoutSurvivor,
    StormSurvivor,
    SandboxExplorer,
}

impl AchievementId {
    pub const ALL: [Self; 32] = [
        Self::FirstRack,
        Self::TenRacks,
        Self::TwentyFiveRacks,
        Self::FiftyRacks,
        Self::HundredRacks,
        Self::TwoHubs,
        Self::FourHubs,
        Self::GlobalMonopoly,
        Self::ZeroOutages,
        Self::FirstContract,
        Self::TenContracts,
        Self::FirstModel,
        Self::FiveModels,
        Self::Frontier100T,
        Self::FirstTech,
        Self::TenTechs,
        Self::FirstMillion,
        Self::TenMillion,
        Self::HundredMillion,
        Self::Billionaire,
        Self::PrestigeOne,
        Self::PrestigeThree,
        Self::PrestigeFive,
        Self::GreenGrid,
        Self::NuclearPowered,
        Self::SubseaArchitect,
        Self::DebtFree,
        Self::PromoHunter,
        Self::BoostMaster,
        Self::BlackoutSurvivor,
        Self::StormSurvivor,
        Self::SandboxExplorer,
    ];

    pub const fn title(self) -> &'static str {
        match self {
            Self::FirstRack => "First Rack",
            Self::TenRacks => "Cluster Operator",
            Self::TwentyFiveRacks => "Hyperscale Builder",
            Self::FiftyRacks => "Megascale Architect",
            Self::HundredRacks => "Planetary Compute",
            Self::TwoHubs => "Bicoastal Network",
            Self::FourHubs => "Continental Backbone",
            Self::GlobalMonopoly => "Global Monopoly",
            Self::ZeroOutages => "Zero Outages",
            Self::FirstContract => "First SLA",
            Self::TenContracts => "Trusted Provider",
            Self::FirstModel => "Hello Weights",
            Self::FiveModels => "Model Foundry",
            Self::Frontier100T => "100T+ Frontier",
            Self::FirstTech => "Lab Breakthrough",
            Self::TenTechs => "Deep Tech Titan",
            Self::FirstMillion => "Unicorn Status",
            Self::TenMillion => "Decacorn",
            Self::HundredMillion => "Centicorn",
            Self::Billionaire => "Trillion-Token Club",
            Self::PrestigeOne => "Next-Gen Architecture",
            Self::PrestigeThree => "Serial Founder",
            Self::PrestigeFive => "Singularity Steward",
            Self::GreenGrid => "Net-Zero Grid",
            Self::NuclearPowered => "Atomic Compute",
            Self::SubseaArchitect => "Subsea Architect",
            Self::DebtFree => "Debt Free",
            Self::PromoHunter => "Insider Code",
            Self::BoostMaster => "Overdrive",
            Self::BlackoutSurvivor => "UPS Resilient",
            Self::StormSurvivor => "Storm-Hardened",
            Self::SandboxExplorer => "Sandbox Godmode",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::FirstRack => "Operate at least 2 compute racks.",
            Self::TenRacks => "Reach 10 total compute racks.",
            Self::TwentyFiveRacks => "Reach 25 total compute racks.",
            Self::FiftyRacks => "Reach 50 total compute racks.",
            Self::HundredRacks => "Reach 100 total compute racks.",
            Self::TwoHubs => "Own 2 regional hubs.",
            Self::FourHubs => "Own 4 regional hubs.",
            Self::GlobalMonopoly => "Own all 7 global network hubs.",
            Self::ZeroOutages => "Maintain 100% uptime with 3+ owned hubs.",
            Self::FirstContract => "Complete 1 enterprise contract.",
            Self::TenContracts => "Reach 500+ reputation.",
            Self::FirstModel => "Train your first AI model.",
            Self::FiveModels => "Train 5 AI models.",
            Self::Frontier100T => "Unlock Quantum Error Correction for 100T+ models.",
            Self::FirstTech => "Unlock your first research technology.",
            Self::TenTechs => "Unlock 10 research technologies.",
            Self::FirstMillion => "Reach $1M empire valuation.",
            Self::TenMillion => "Reach $10M empire valuation.",
            Self::HundredMillion => "Reach $100M empire valuation.",
            Self::Billionaire => "Reach $1B empire valuation.",
            Self::PrestigeOne => "Complete 1 Prestige reset.",
            Self::PrestigeThree => "Earn 3+ Compute Shards.",
            Self::PrestigeFive => "Earn 10+ Compute Shards.",
            Self::GreenGrid => "Build 5+ renewable generators (solar/wind/SMR).",
            Self::NuclearPowered => "Build a Small Modular Reactor.",
            Self::SubseaArchitect => "Build 3+ private subsea cables.",
            Self::DebtFree => "Repay a bank loan in full.",
            Self::PromoHunter => "Redeem a promo or event code.",
            Self::BoostMaster => "Activate a temporary boost consumable.",
            Self::BlackoutSurvivor => "Survive a global grid blackout.",
            Self::StormSurvivor => "Endure a solar storm / fiber cut event.",
            Self::SandboxExplorer => "Toggle Sandbox / Creative Mode.",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BalancePack {
    pub name: String,
    pub income_multiplier: f64,
    pub power_cost_multiplier: f64,
    pub training_speed_multiplier: f32,
    pub research_speed_multiplier: f32,
    pub cooling_efficiency_multiplier: f32,
}

impl Default for BalancePack {
    fn default() -> Self {
        Self {
            name: "Standard Balance".to_string(),
            income_multiplier: 1.0,
            power_cost_multiplier: 1.0,
            training_speed_multiplier: 1.0,
            research_speed_multiplier: 1.0,
            cooling_efficiency_multiplier: 1.0,
        }
    }
}

impl BalancePack {
    pub fn sanitized(mut self) -> Self {
        let clamp_f64 = |v: f64| {
            if v.is_finite() {
                v.clamp(0.1, 20.0)
            } else {
                1.0
            }
        };
        let clamp_f32 = |v: f32| {
            if v.is_finite() {
                v.clamp(0.1, 20.0)
            } else {
                1.0
            }
        };
        self.income_multiplier = clamp_f64(self.income_multiplier);
        self.power_cost_multiplier = clamp_f64(self.power_cost_multiplier);
        self.training_speed_multiplier = clamp_f32(self.training_speed_multiplier);
        self.research_speed_multiplier = clamp_f32(self.research_speed_multiplier);
        self.cooling_efficiency_multiplier = clamp_f32(self.cooling_efficiency_multiplier);
        self
    }

    pub fn mods_dir() -> Result<PathBuf> {
        Ok(crate::config::app_data_dir()?.join("mods"))
    }

    pub fn list_available() -> Vec<String> {
        let Ok(dir) = Self::mods_dir() else {
            return Vec::new();
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let ext = path.extension()?.to_str()?;
                if ext.eq_ignore_ascii_case("toml") || ext.eq_ignore_ascii_case("json") {
                    path.file_name()?.to_str().map(str::to_string)
                } else {
                    None
                }
            })
            .collect();
        names.sort();
        names
    }

    pub fn load_file(file_name: &str) -> Result<Self> {
        let path = Self::mods_dir()?.join(file_name);
        let raw = fs::read_to_string(&path)
            .with_context(|| format!("Could not read balance pack {}", path.display()))?;
        let parsed: Self = if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            serde_json::from_str(&raw)
                .with_context(|| format!("Invalid JSON in {}", path.display()))?
        } else {
            toml::from_str(&raw).with_context(|| format!("Invalid TOML in {}", path.display()))?
        };
        Ok(parsed.sanitized())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfflineSummary {
    pub elapsed_seconds: u64,
    pub credits_earned: f64,
    pub training_seconds_gained: f32,
}

pub fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn current_unix_day() -> u64 {
    current_unix_seconds() / 86_400
}

pub fn spot_price_multiplier(day_time_seconds: f32, longitude_deg: f32) -> f64 {
    let local_phase = (day_time_seconds / DAY_CYCLE_SECONDS) + (longitude_deg / 360.0);
    let wave = (local_phase * TAU).sin();
    (1.0 + wave as f64 * 0.35).clamp(0.65, 1.45)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{RegionId, Simulation};

    #[test]
    fn spot_prices_fluctuate_by_time_and_region() {
        let tokyo_morning = spot_price_multiplier(60.0, 139.7);
        let tokyo_night = spot_price_multiplier(180.0, 139.7);
        assert_ne!(tokyo_morning, tokyo_night);
        assert!((0.65..=1.45).contains(&tokyo_morning));
        assert!((0.65..=1.45).contains(&tokyo_night));
    }

    #[test]
    fn boosts_promo_codes_and_loans_work() {
        let mut sim = Simulation::new();
        let msg = sim.redeem_promo_code("marwan").expect("promo code valid");
        assert!(msg.contains("MARWAN"));
        assert!(sim.redeem_promo_code("MARWAN").is_err());

        sim.activate_boost(BoostKind::Income2x)
            .expect("boost charge from promo");
        assert!(sim.boosts.income_2x_remaining_secs > 0.0);

        let before = sim.credits;
        sim.take_loan(2_500.0).expect("within credit limit");
        assert_eq!(sim.credits, before + 2_500.0);
        assert_eq!(sim.loans.principal_owed, 2_500.0);
        sim.repay_loan(2_500.0).expect("repay full loan");
        assert_eq!(sim.loans.principal_owed, 0.0);
        assert_eq!(sim.debt_repaid_count, 1);
    }

    #[test]
    fn prestige_perks_and_achievements_and_export_import_work() {
        let mut sim = Simulation::new();
        sim.prestige_shards = 3;
        sim.buy_prestige_perk(PrestigePerkKind::StartingCash)
            .expect("can buy starting cash perk");
        assert_eq!(sim.prestige_perks.starting_cash_level, 1);
        assert!((sim.prestige_perks.starting_cash_multiplier() - 1.25).abs() < 1e-6);

        sim.toggle_sandbox_mode();
        assert!(sim.sandbox_mode);
        assert!(sim.credits >= 1_000_000_000.0);
        sim.tick(1.0);
        assert!(sim.achievements.contains(&AchievementId::SandboxExplorer));
        assert_eq!(AchievementId::ALL.len(), 32);

        let json = sim.export_save_json().expect("export json");
        let imported = Simulation::import_save_json(&json).expect("import json");
        assert_eq!(imported.prestige_perks.starting_cash_level, 1);
        assert!(imported.node(RegionId::TokyoHq).owned);
    }

    #[test]
    fn streak_and_balance_pack_are_bounded() {
        let mut streak = StreakState::default();
        assert_eq!(streak.check_login(100), Some((1, 500.0)));
        assert_eq!(streak.check_login(100), None);
        assert_eq!(streak.check_login(101), Some((2, 1_000.0)));

        let pack = BalancePack {
            name: "Extreme".to_string(),
            income_multiplier: 999.0,
            power_cost_multiplier: -5.0,
            training_speed_multiplier: f32::NAN,
            research_speed_multiplier: 2.0,
            cooling_efficiency_multiplier: 1.5,
        }
        .sanitized();
        assert_eq!(pack.income_multiplier, 20.0);
        assert_eq!(pack.power_cost_multiplier, 0.1);
        assert_eq!(pack.training_speed_multiplier, 1.0);
    }
}
