use egui::{Color32, Context, RichText, Stroke, Vec2};

use crate::sim::{OrbitalDataCenter, RegionId, ScenarioKind, Simulation, UnderseaDataCenter};

use super::{brand_mark, icon_choice, UiAction, UiIcon, UiState};

pub fn draw_hub_automation_controls(
    ui: &mut egui::Ui,
    state: &mut UiState,
    simulation: &Simulation,
    id: RegionId,
) {
    let node = simulation.node(id);
    ui.separator();
    ui.heading("AUTOMATION & BLUEPRINTS");
    ui.horizontal(|ui| {
        if ui
            .selectable_label(
                node.auto_overclock_governor,
                "Auto-Overclock Governor (84°C/70°C)",
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::ToggleGovernor(id));
        }
        if ui
            .add_enabled(
                node.operational && node.temperature_c < 80.0 && node.racks > 0,
                egui::Button::new("Rolling Upgrade Rack"),
            )
            .on_hover_text("Zero-downtime single-rack upgrade while hub stays <80°C")
            .clicked()
        {
            state.pending_action = Some(UiAction::RollingUpgradeRack(id));
        }
    });

    ui.horizontal(|ui| {
        ui.text_edit_singleline(&mut state.blueprint_name_draft);
        if ui.button("Save Blueprint").clicked() {
            let name = state.blueprint_name_draft.clone();
            state.pending_action = Some(UiAction::SaveBlueprint(id, name));
        }
    });
    if !simulation.blueprints.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (idx, bp) in simulation.blueprints.iter().enumerate() {
                if ui
                    .button(format!(
                        "Stamp '{}' ({}R/{}C)",
                        bp.name, bp.racks, bp.cooling_units
                    ))
                    .clicked()
                {
                    state.pending_action = Some(UiAction::ApplyBlueprint(id, idx));
                }
            }
        });
    }
}

pub fn draw_section8_shop_and_endgame(
    ui: &mut egui::Ui,
    state: &mut UiState,
    simulation: &Simulation,
) {
    ui.separator();
    ui.heading("SMART POWER ARBITRAGE");
    let cheapest_label = simulation
        .cheapest_power_hub()
        .map(|(id, rate)| format!("Cheapest now: {} (${rate:.3}/kWh)", id.spec().name))
        .unwrap_or_else(|| "No active hubs".to_owned());
    ui.horizontal(|ui| {
        if ui
            .selectable_label(
                simulation.smart_power_arbitrage,
                "Smart Power Arbitrage (+12% Training)",
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::TogglePowerArbitrage);
        }
        ui.label(RichText::new(cheapest_label).small().color(Color32::GRAY));
    });

    ui.separator();
    ui.heading("ORBITAL & UNDERSEA DATA CENTERS");
    if !simulation.orbital_dc.unlocked {
        if ui
            .add_enabled(
                simulation.sandbox_mode
                    || (simulation.credits >= OrbitalDataCenter::UNLOCK_COST
                        && simulation.reputation >= OrbitalDataCenter::UNLOCK_REP),
                egui::Button::new(format!(
                    "Launch Orbital DC · ${:.0} · {} Rep (Solar + Vacuum Cooling)",
                    OrbitalDataCenter::UNLOCK_COST,
                    OrbitalDataCenter::UNLOCK_REP
                )),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::UnlockOrbitalDc);
        }
    } else {
        ui.horizontal(|ui| {
            ui.label(format!(
                "Orbital DC: {} Solar Racks · {:.0} TFLOPS · +${:.1}/s",
                simulation.orbital_dc.racks,
                simulation.orbital_dc.tflops(),
                simulation.orbital_dc.income_per_second()
            ));
            let cost = simulation.orbital_dc.rack_cost();
            if ui
                .add_enabled(
                    simulation.sandbox_mode || simulation.credits >= cost,
                    egui::Button::new(format!("+Orbital Rack (${cost:.0})")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::AddOrbitalRack);
            }
        });
    }

    if !simulation.undersea_dc.unlocked {
        if ui
            .add_enabled(
                simulation.sandbox_mode
                    || (simulation.credits >= UnderseaDataCenter::UNLOCK_COST
                        && simulation.reputation >= UnderseaDataCenter::UNLOCK_REP),
                egui::Button::new(format!(
                    "Deploy Undersea Pods · ${:.0} · {} Rep (4°C Liquid Cooling)",
                    UnderseaDataCenter::UNLOCK_COST,
                    UnderseaDataCenter::UNLOCK_REP
                )),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::UnlockUnderseaDc);
        }
    } else {
        ui.horizontal(|ui| {
            ui.label(format!(
                "Undersea DC: {} Ocean Pods · {:.0} TFLOPS · +${:.1}/s",
                simulation.undersea_dc.pods,
                simulation.undersea_dc.tflops(),
                simulation.undersea_dc.income_per_second()
            ));
            let cost = simulation.undersea_dc.pod_cost();
            if ui
                .add_enabled(
                    simulation.sandbox_mode || simulation.credits >= cost,
                    egui::Button::new(format!("+Ocean Pod (${cost:.0})")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::AddUnderseaPod);
            }
        });
    }

    ui.separator();
    ui.heading("LIVE SCENARIO CHALLENGES");
    if let Some(active) = simulation.scenario.active {
        ui.label(
            RichText::new(format!(
                "ACTIVE: {} ({:.0}s left)",
                active.name(),
                simulation.scenario.remaining_seconds
            ))
            .strong()
            .color(Color32::from_rgb(251, 191, 36)),
        );
    }
    for kind in ScenarioKind::ALL {
        let done = simulation.scenario.completed.contains(&kind);
        ui.horizontal(|ui| {
            let label = if done {
                format!("✓ {}", kind.name())
            } else {
                kind.name().to_string()
            };
            if ui
                .add_enabled(
                    simulation.scenario.active.is_none(),
                    egui::Button::new(label),
                )
                .on_hover_text(kind.description())
                .clicked()
            {
                state.pending_action = Some(UiAction::StartScenario(kind));
            }
        });
    }
}

pub fn draw_branding_editor(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.separator();
    ui.heading("CUSTOM PLAYER BRANDING");
    ui.horizontal(|ui| {
        ui.label("Company:");
        ui.text_edit_singleline(&mut state.brand_name_draft);
    });
    ui.horizontal(|ui| {
        ui.label("HQ City:");
        egui::ComboBox::from_id_salt("brand_hq_combo")
            .selected_text(state.brand_hq_draft.spec().name)
            .show_ui(ui, |ui| {
                for region in RegionId::ALL {
                    ui.selectable_value(&mut state.brand_hq_draft, region, region.spec().name);
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("Emblem:");
        for (emblem, icon, name) in [
            ("◆", UiIcon::Brand, "Core"),
            ("⚡", UiIcon::Tech, "Pulse"),
            ("❖", UiIcon::Consortium, "Network"),
            ("✦", UiIcon::Models, "Model"),
            ("♛", UiIcon::Leaders, "Crown"),
            ("◉", UiIcon::Updates, "Orbit"),
        ] {
            if icon_choice(
                ui,
                icon,
                state.brand_emblem_draft == emblem,
                Color32::from_rgb(189, 148, 255),
            )
            .on_hover_text(name)
            .clicked()
            {
                state.brand_emblem_draft = emblem.to_string();
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label("Accent:");
        for (name, rgb) in [
            ("Purple", [124, 58, 237]),
            ("Cyan", [34, 211, 238]),
            ("Emerald", [52, 211, 153]),
            ("Crimson", [225, 29, 72]),
            ("Amber", [245, 158, 11]),
        ] {
            if ui
                .selectable_label(state.brand_color_draft == rgb, name)
                .clicked()
            {
                state.brand_color_draft = rgb;
            }
        }
    });
    if ui.button("APPLY BRANDING").clicked() {
        state.pending_action = Some(UiAction::SetBranding(
            state.brand_name_draft.clone(),
            state.brand_hq_draft,
            state.brand_color_draft,
            state.brand_emblem_draft.clone(),
        ));
    }
    ui.horizontal(|ui| {
        brand_mark(
            ui,
            &simulation.branding.emblem,
            simulation.branding.accent_rgb,
        );
        ui.label(
            RichText::new(format!(
                "{} ({})",
                simulation.branding.company_name,
                simulation.branding.hq_city.spec().name
            ))
            .small()
            .color(Color32::GRAY),
        );
    });
}

pub fn draw_agi_crisis_modal(context: &Context, state: &mut UiState, simulation: &Simulation) {
    if !simulation.agi_crisis.active {
        return;
    }
    egui::Window::new("⚠ AGI ALIGNMENT ENDGAME CRISIS")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 64.0))
        .show(context, |ui| {
            ui.label(
                RichText::new(format!(
                    "Stabilize alignment >= 80% within {:.0}s for +2 Prestige Shards!",
                    simulation.agi_crisis.remaining_seconds
                ))
                .color(Color32::from_rgb(248, 113, 113)),
            );
            ui.add(
                egui::ProgressBar::new(simulation.agi_crisis.alignment_score / 100.0).text(
                    format!("Alignment: {:.0}%", simulation.agi_crisis.alignment_score),
                ),
            );
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        simulation.sandbox_mode || simulation.credits >= 1_000.0,
                        egui::Button::new("Safety Audit ($1,000 · +9%)"),
                    )
                    .clicked()
                {
                    state.pending_action = Some(UiAction::AgiCrisisAction(false));
                }
                if ui
                    .add_enabled(
                        simulation.sandbox_mode || simulation.credits >= 2_500.0,
                        egui::Button::new("Deep Containment ($2,500 · +18%)"),
                    )
                    .clicked()
                {
                    state.pending_action = Some(UiAction::AgiCrisisAction(true));
                }
            });
        });
}

pub fn draw_board_report_modal(context: &Context, state: &mut UiState, simulation: &Simulation) {
    let Some(report) = simulation.pending_board_report.as_ref() else {
        return;
    };
    egui::Window::new(format!("WEEKLY BOARD REPORT · WEEK {}", report.week))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 76.0))
        .frame(
            egui::Frame::window(&context.style())
                .fill(Color32::from_rgba_unmultiplied(15, 18, 28, 245))
                .stroke(Stroke::new(1.2_f32, Color32::from_rgb(34, 211, 238))),
        )
        .show(context, |ui| {
            ui.label(format!("Valuation: ${:.0}", report.valuation));
            let growth_color = if report.growth_pct >= 0.0 {
                Color32::from_rgb(74, 222, 128)
            } else {
                Color32::from_rgb(248, 113, 113)
            };
            ui.label(
                RichText::new(format!("Weekly Growth: {:+.1}%", report.growth_pct))
                    .strong()
                    .color(growth_color),
            );
            if let Some(best) = report.best_hub {
                ui.label(format!(
                    "Best Hub: {} (${:+.2}/s)",
                    best.spec().name,
                    report.best_hub_net
                ));
            }
            if let Some(rival) = report.top_rival.as_deref() {
                ui.label(format!(
                    "Top Rival: {rival} (${:.0})",
                    report.top_rival_valuation
                ));
            }
            if ui.button("Acknowledge").clicked() {
                state.pending_action = Some(UiAction::DismissBoardReport);
            }
        });
}
