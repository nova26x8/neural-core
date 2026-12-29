use serde::{Deserialize, Serialize};

use super::{CoolingTier, OverclockProfile, RackSpecialization, RegionId};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HubBlueprint {
    pub name: String,
    pub racks: u32,
    pub cooling_units: u32,
    pub uplinks: u32,
    pub cooling_tier: CoolingTier,
    pub rack_specialization: RackSpecialization,
    pub overclock: OverclockProfile,
}

impl Default for HubBlueprint {
    fn default() -> Self {
        Self {
            name: "Standard Pod".to_string(),
            racks: 2,
            cooling_units: 2,
            uplinks: 1,
            cooling_tier: CoolingTier::Air,
            rack_specialization: RackSpecialization::Inference,
            overclock: OverclockProfile::Balanced,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OrbitalDataCenter {
    pub unlocked: bool,
    pub racks: u32,
    pub tier: u8,
}

impl OrbitalDataCenter {
    pub const UNLOCK_COST: f64 = 120_000.0;
    pub const UNLOCK_REP: u32 = 200;

    pub fn tflops(&self) -> f32 {
        if !self.unlocked {
            0.0
        } else {
            self.racks as f32 * 95.0 * (1.0 + f32::from(self.tier) * 0.25)
        }
    }

    pub fn income_per_second(&self) -> f64 {
        f64::from(self.tflops()) * 0.032
    }

    pub fn rack_cost(&self) -> f64 {
        12_000.0 * 1.45_f64.powi(self.racks as i32)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UnderseaDataCenter {
    pub unlocked: bool,
    pub pods: u32,
}

impl UnderseaDataCenter {
    pub const UNLOCK_COST: f64 = 85_000.0;
    pub const UNLOCK_REP: u32 = 120;

    pub fn tflops(&self) -> f32 {
        if !self.unlocked {
            0.0
        } else {
            self.pods as f32 * 80.0
        }
    }

    pub fn income_per_second(&self) -> f64 {
        f64::from(self.tflops()) * 0.028
    }

    pub fn pod_cost(&self) -> f64 {
        8_500.0 * 1.4_f64.powi(self.pods as i32)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgiCrisisState {
    pub triggered: bool,
    pub active: bool,
    pub resolved: bool,
    pub alignment_score: f32,
    pub remaining_seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScenarioKind {
    GpuShortage2027,
    GreenOnlyEmpire,
}

impl ScenarioKind {
    pub const ALL: [Self; 2] = [Self::GpuShortage2027, Self::GreenOnlyEmpire];

    pub const fn name(self) -> &'static str {
        match self {
            Self::GpuShortage2027 => "Survive the 2027 GPU Shortage",
            Self::GreenOnlyEmpire => "Green-Only Empire",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::GpuShortage2027 => {
                "180s challenge: Rack costs are 2x. Stay solvent & profitable to win +$15K + 1 Shard."
            }
            Self::GreenOnlyEmpire => {
                "180s challenge: Grid power costs 3x. Power >75% via renewables to win +$20K + 1 Shard."
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScenarioState {
    pub active: Option<ScenarioKind>,
    pub remaining_seconds: f32,
    pub completed: Vec<ScenarioKind>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardReport {
    pub week: u32,
    pub valuation: f64,
    pub growth_pct: f64,
    pub best_hub: Option<RegionId>,
    pub best_hub_net: f64,
    pub top_rival: Option<String>,
    pub top_rival_valuation: f64,
}

impl Default for BoardReport {
    fn default() -> Self {
        Self {
            week: 1,
            valuation: 0.0,
            growth_pct: 0.0,
            best_hub: None,
            best_hub_net: 0.0,
            top_rival: None,
            top_rival_valuation: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerBranding {
    pub company_name: String,
    pub hq_city: RegionId,
    pub accent_rgb: [u8; 3],
    pub emblem: String,
}

impl Default for PlayerBranding {
    fn default() -> Self {
        Self {
            company_name: "GLOBAL AI".to_string(),
            hq_city: RegionId::TokyoHq,
            accent_rgb: [124, 58, 237],
            emblem: "◆".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{BuildingKind, OverclockProfile, RegionId, Simulation};

    #[test]
    fn auto_overclock_governor_throttles_at_84c_and_restores_at_70c() {
        let mut sim = Simulation::new();
        sim.toggle_auto_overclock_governor(RegionId::TokyoHq);
        sim.node_mut(RegionId::TokyoHq).overclock = OverclockProfile::Overdrive;
        sim.node_mut(RegionId::TokyoHq).temperature_c = 86.0;
        sim.tick(0.1);
        assert_eq!(sim.node(RegionId::TokyoHq).overclock, OverclockProfile::Eco);

        sim.node_mut(RegionId::TokyoHq).temperature_c = 68.0;
        sim.tick(0.1);
        assert_eq!(
            sim.node(RegionId::TokyoHq).overclock,
            OverclockProfile::Overdrive
        );
    }

    #[test]
    fn blueprints_rolling_upgrades_and_arbitrage_work() {
        let mut sim = Simulation::new();
        sim.credits = 500_000.0;
        sim.reputation = 500;
        sim.build(RegionId::TokyoHq, BuildingKind::GpuRack)
            .expect("add rack");
        sim.save_hub_blueprint(RegionId::TokyoHq, "Alpha".to_string())
            .expect("save blueprint");
        assert_eq!(sim.blueprints.len(), 1);

        sim.unlock(RegionId::Europe).expect("unlock europe");
        let built = sim
            .apply_hub_blueprint(RegionId::Europe, 0)
            .expect("stamp blueprint");
        assert!(built > 0);
        assert_eq!(sim.node(RegionId::Europe).racks, 2);

        let upgraded = sim
            .rolling_upgrade_rack(RegionId::TokyoHq)
            .expect("rolling upgrade while cool");
        assert_eq!(sim.node(RegionId::TokyoHq).rack_tiers[upgraded], 2);

        sim.toggle_smart_power_arbitrage();
        assert!(sim.smart_power_arbitrage);
        assert!(sim.cheapest_power_hub().is_some());
    }

    #[test]
    fn orbital_undersea_agi_crisis_scenarios_and_branding_work() {
        let mut sim = Simulation::new();
        sim.credits = 1_500_000.0;
        sim.reputation = 500;

        sim.unlock_orbital_dc().expect("unlock orbital");
        sim.add_orbital_rack().expect("add orbital rack");
        assert!(sim.orbital_dc.tflops() > 0.0);

        sim.unlock_undersea_dc().expect("unlock undersea");
        sim.add_undersea_pod().expect("add undersea pod");
        assert!(sim.undersea_dc.income_per_second() > 0.0);

        sim.tick(1.0);
        assert!(sim.agi_crisis.triggered);
        while sim.agi_crisis.active {
            sim.agi_crisis_action(true).expect("stabilize agi");
        }
        assert!(sim.agi_crisis.resolved);

        sim.start_scenario(ScenarioKind::GpuShortage2027)
            .expect("start scenario");
        assert_eq!(sim.scenario.active, Some(ScenarioKind::GpuShortage2027));

        sim.set_branding(
            "HYPERION LABS".to_string(),
            RegionId::Europe,
            [34, 211, 238],
            "⚡".to_string(),
        );
        assert_eq!(sim.branding.company_name, "HYPERION LABS");
        assert!(sim.node(RegionId::Europe).owned);
    }

    #[test]
    fn weekly_board_report_generates_after_120_seconds() {
        let mut sim = Simulation::new();
        sim.tick(121.0);
        assert!(sim.pending_board_report.is_some());
        let report = sim.pending_board_report.as_ref().unwrap();
        assert_eq!(report.week, 1);
        assert!(report.best_hub.is_some());
    }
}
