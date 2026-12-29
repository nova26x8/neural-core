use egui::{Color32, Context, Pos2, RichText, Stroke, Vec2};

use crate::{
    config::GameConfig,
    sim::{
        economy_events::{AchievementId, BalancePack, BoostKind, LoanState, PrestigePerkKind},
        RegionId, Simulation,
    },
};

use super::{UiAction, UiState};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HubSortColumn {
    Name,
    Racks,
    NetPerSec,
    CostPerKwh,
    SpotMult,
    Temp,
    Uptime,
    Roi,
}

pub fn draw_profit_breakdown_tooltip(ui: &mut egui::Ui, simulation: &Simulation) {
    let b = &simulation.last_profit_breakdown;
    ui.label(RichText::new("PROFIT BREAKDOWN / SEC").strong());
    ui.separator();
    ui.label(
        RichText::new(format!("+ API / Inference: ${:.2}/s", b.api_income))
            .color(Color32::from_rgb(74, 222, 128)),
    );
    ui.label(
        RichText::new(format!("+ Contracts: ${:.2}/s", b.contract_income))
            .color(Color32::from_rgb(74, 222, 128)),
    );
    ui.label(
        RichText::new(format!("+ Patent Royalties: ${:.2}/s", b.royalty_income))
            .color(Color32::from_rgb(74, 222, 128)),
    );
    ui.label(
        RichText::new(format!("+ Green Rebates: ${:.2}/s", b.green_rebates))
            .color(Color32::from_rgb(52, 211, 153)),
    );
    ui.separator();
    ui.label(
        RichText::new(format!(
            "- Grid Power & Upkeep: ${:.2}/s",
            b.grid_power_cost
        ))
        .color(Color32::from_rgb(248, 113, 113)),
    );
    ui.label(
        RichText::new(format!("- Carbon Tax: ${:.2}/s", b.carbon_tax))
            .color(Color32::from_rgb(251, 146, 60)),
    );
    ui.label(
        RichText::new(format!("- Staff Payroll: ${:.2}/s", b.payroll_cost))
            .color(Color32::from_rgb(248, 113, 113)),
    );
    ui.label(
        RichText::new(format!("- Loan Interest: ${:.2}/s", b.loan_interest))
            .color(Color32::from_rgb(248, 113, 113)),
    );
    ui.separator();
    let net_color = if b.net_per_sec >= 0.0 {
        Color32::from_rgb(74, 222, 128)
    } else {
        Color32::from_rgb(248, 113, 113)
    };
    ui.label(
        RichText::new(format!("NET TOTAL: ${:+.2}/s", b.net_per_sec))
            .strong()
            .color(net_color),
    );
}

pub fn draw_analytics_tab(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.heading("10-MINUTE ROLLING ANALYTICS");
    let samples = &simulation.analytics.samples;
    if samples.is_empty() {
        ui.label("Collecting telemetry samples (1 Hz)...");
    } else {
        let cash: Vec<f32> = samples.iter().map(|s| s.cash as f32).collect();
        let net: Vec<f32> = samples.iter().map(|s| s.net_per_sec as f32).collect();
        let val: Vec<f32> = samples.iter().map(|s| s.valuation as f32).collect();
        let tps: Vec<f32> = samples.iter().map(|s| s.tps as f32 / 1_000.0).collect();
        let power: Vec<f32> = samples.iter().map(|s| s.power_kw).collect();
        let temp: Vec<f32> = samples.iter().map(|s| s.avg_temp_c).collect();

        draw_rolling_chart(ui, "Cash ($)", &cash, Color32::WHITE);
        draw_rolling_chart(
            ui,
            "Net Income ($/s)",
            &net,
            Color32::from_rgb(74, 222, 128),
        );
        draw_rolling_chart(ui, "Valuation ($)", &val, Color32::from_rgb(251, 191, 36));
        draw_rolling_chart(
            ui,
            "Throughput (K TPS)",
            &tps,
            Color32::from_rgb(34, 211, 238),
        );
        draw_rolling_chart(
            ui,
            "Power Draw (kW)",
            &power,
            Color32::from_rgb(168, 85, 247),
        );
        draw_rolling_chart(
            ui,
            "Avg Hub Temp (°C)",
            &temp,
            Color32::from_rgb(248, 113, 113),
        );
    }

    ui.separator();
    ui.heading("HUB COMPARISON TABLE");
    let mut rows: Vec<(
        RegionId,
        &'static str,
        bool,
        u32,
        f64,
        f32,
        f64,
        f32,
        f32,
        f64,
    )> = RegionId::ALL
        .into_iter()
        .map(|id| {
            let spec = id.spec();
            let node = simulation.node(id);
            let stats = simulation.node_stats(id);
            let spot = simulation.spot_price_for_region(id);
            let cost_kwh = spec.electricity_rate * spot as f32;
            let roi = if node.owned && spec.unlock_cost > 0.0 {
                (stats.net_income_per_second * 3600.0) / spec.unlock_cost * 100.0
            } else if node.owned {
                stats.net_income_per_second * 10.0
            } else {
                0.0
            };
            (
                id,
                spec.name,
                node.owned,
                node.racks,
                stats.net_income_per_second,
                cost_kwh,
                spot,
                stats.temperature_c,
                stats.uptime_sla_percent,
                roi,
            )
        })
        .collect();

    rows.sort_by(|a, b| {
        let ord = match state.hub_sort_col {
            HubSortColumn::Name => a.1.cmp(b.1),
            HubSortColumn::Racks => a.3.cmp(&b.3),
            HubSortColumn::NetPerSec => a.4.partial_cmp(&b.4).unwrap_or(std::cmp::Ordering::Equal),
            HubSortColumn::CostPerKwh => a.5.partial_cmp(&b.5).unwrap_or(std::cmp::Ordering::Equal),
            HubSortColumn::SpotMult => a.6.partial_cmp(&b.6).unwrap_or(std::cmp::Ordering::Equal),
            HubSortColumn::Temp => a.7.partial_cmp(&b.7).unwrap_or(std::cmp::Ordering::Equal),
            HubSortColumn::Uptime => a.8.partial_cmp(&b.8).unwrap_or(std::cmp::Ordering::Equal),
            HubSortColumn::Roi => a.9.partial_cmp(&b.9).unwrap_or(std::cmp::Ordering::Equal),
        };
        if state.hub_sort_asc {
            ord
        } else {
            ord.reverse()
        }
    });

    egui::Grid::new("hub_comparison_grid")
        .striped(true)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            let sort_btn =
                |ui: &mut egui::Ui, state: &mut UiState, col: HubSortColumn, label: &str| {
                    let arrow = if state.hub_sort_col == col {
                        if state.hub_sort_asc {
                            " ▲"
                        } else {
                            " ▼"
                        }
                    } else {
                        ""
                    };
                    if ui.small_button(format!("{label}{arrow}")).clicked() {
                        if state.hub_sort_col == col {
                            state.hub_sort_asc = !state.hub_sort_asc;
                        } else {
                            state.hub_sort_col = col;
                            state.hub_sort_asc = false;
                        }
                    }
                };
            sort_btn(ui, state, HubSortColumn::Name, "Hub");
            sort_btn(ui, state, HubSortColumn::Racks, "Racks");
            sort_btn(ui, state, HubSortColumn::NetPerSec, "Net/s");
            sort_btn(ui, state, HubSortColumn::CostPerKwh, "$/kWh");
            sort_btn(ui, state, HubSortColumn::SpotMult, "Spot");
            sort_btn(ui, state, HubSortColumn::Temp, "Temp");
            sort_btn(ui, state, HubSortColumn::Uptime, "SLA%");
            sort_btn(ui, state, HubSortColumn::Roi, "ROI/hr");
            ui.end_row();

            for (id, name, owned, racks, net, cost_kwh, spot, temp, uptime, roi) in rows {
                if ui
                    .selectable_label(state.selected_node == Some(id), name)
                    .clicked()
                {
                    state.pending_action = Some(UiAction::FocusNode(id));
                }
                ui.label(if owned {
                    format!("{racks}")
                } else {
                    "Locked".to_owned()
                });
                ui.label(format!("${net:+.2}"));
                ui.label(format!("${cost_kwh:.2}"));
                ui.label(format!("{spot:.2}x"));
                ui.label(format!("{temp:.0}°C"));
                ui.label(format!("{uptime:.1}%"));
                ui.label(format!("{roi:.1}%"));
                ui.end_row();
            }
        });
}

fn draw_rolling_chart(ui: &mut egui::Ui, label: &str, values: &[f32], color: Color32) {
    let latest = values.last().copied().unwrap_or(0.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).small().color(Color32::GRAY));
        ui.label(
            RichText::new(format!("{latest:.2}"))
                .small()
                .strong()
                .color(color),
        );
    });
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(180.0), 42.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, Color32::from_rgb(10, 12, 18));
    if values.len() < 2 {
        return;
    }
    let min = values.iter().copied().fold(f32::INFINITY, f32::min);
    let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span = (max - min).max(1e-3);
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = rect.left() + (i as f32 / (values.len() - 1) as f32) * rect.width();
            let y = rect.bottom() - ((v - min) / span) * (rect.height() - 6.0) - 3.0;
            Pos2::new(x, y)
        })
        .collect();
    painter.add(egui::Shape::line(pts, Stroke::new(1.5_f32, color)));
}

pub fn draw_achievements_tab(ui: &mut egui::Ui, simulation: &Simulation) {
    let total = AchievementId::ALL.len();
    let unlocked = simulation.achievements.len();
    ui.heading(format!("ACHIEVEMENTS ({unlocked} / {total})"));
    ui.add(egui::ProgressBar::new(unlocked as f32 / total as f32).show_percentage());
    ui.separator();
    for id in AchievementId::ALL {
        let earned = simulation.achievements.contains(&id);
        let badge_color = if earned {
            Color32::from_rgb(251, 191, 36)
        } else {
            Color32::from_rgb(90, 96, 115)
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(if earned { "★" } else { "☆" }).color(badge_color));
            ui.vertical(|ui| {
                ui.label(RichText::new(id.title()).strong().color(badge_color));
                ui.label(RichText::new(id.description()).small().color(Color32::GRAY));
            });
        });
    }
}

pub fn draw_section7_shop(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.separator();
    ui.heading("TEMPORARY BOOST CONSUMABLES");
    for kind in BoostKind::ALL {
        let charges = simulation.boosts.charges(kind);
        ui.horizontal(|ui| {
            ui.label(format!("{} (Owned: {charges})", kind.name()));
            if ui
                .add_enabled(
                    simulation.credits >= kind.shop_cost() || simulation.sandbox_mode,
                    egui::Button::new(format!("Buy ${:.0}", kind.shop_cost())),
                )
                .on_hover_text(kind.description())
                .clicked()
            {
                state.pending_action = Some(UiAction::BuyBoost(kind));
            }
            if ui
                .add_enabled(charges > 0, egui::Button::new("Activate"))
                .clicked()
            {
                state.pending_action = Some(UiAction::ActivateBoost(kind));
            }
        });
    }

    ui.separator();
    ui.heading("PROMO / EVENT CODE");
    ui.horizontal(|ui| {
        ui.text_edit_singleline(&mut state.promo_code_input);
        if ui.button("REDEEM").clicked() {
            let code = state.promo_code_input.clone();
            state.pending_action = Some(UiAction::RedeemPromoCode(code));
        }
    });
    ui.label(
        RichText::new("Try creator codes like MARWAN or LAUNCH.")
            .small()
            .color(Color32::GRAY),
    );

    ui.separator();
    ui.heading("LOANS & CREDIT LINE");
    let limit = LoanState::credit_limit(simulation.valuation(), simulation.reputation);
    ui.label(format!(
        "Debt: ${:.0} / Limit: ${:.0}  (Interest: ${:.2}/s)",
        simulation.loans.principal_owed,
        limit,
        simulation.loans.interest_per_second()
    ));
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                simulation.loans.principal_owed + 2_500.0 <= limit,
                egui::Button::new("Borrow $2,500"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::TakeLoan(2_500.0));
        }
        if ui
            .add_enabled(
                simulation.loans.principal_owed > 0.0 && simulation.credits >= 1_000.0,
                egui::Button::new("Repay $1,000"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::RepayLoan(1_000.0));
        }
        if ui
            .add_enabled(
                simulation.loans.principal_owed > 0.0
                    && simulation.credits >= simulation.loans.principal_owed,
                egui::Button::new("Repay All"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::RepayLoan(simulation.loans.principal_owed));
        }
    });

    ui.separator();
    ui.heading("PRESTIGE: NEXT-GEN ARCHITECTURE");
    ui.label(format!(
        "Compute Shards: {}  •  Resets: {}",
        simulation.prestige_shards, simulation.prestige_count
    ));
    if ui
        .add_enabled(
            simulation.prestige_available(),
            egui::Button::new("PRESTIGE RESET (Requires $1M Valuation)"),
        )
        .clicked()
    {
        state.pending_action = Some(UiAction::Prestige);
    }
    for perk in PrestigePerkKind::ALL {
        let lvl = simulation.prestige_perks.level(perk);
        let max = perk.max_level();
        let cost = perk.cost(lvl);
        ui.horizontal(|ui| {
            ui.label(format!("{} [{lvl}/{max}]", perk.name()));
            if ui
                .add_enabled(
                    lvl < max && simulation.prestige_shards >= cost,
                    egui::Button::new(if lvl >= max {
                        "MAX".to_owned()
                    } else {
                        format!("{cost} Shards")
                    }),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::BuyPrestigePerk(perk));
            }
        });
    }

    ui.separator();
    ui.heading("EVENTS & SANDBOX");
    ui.horizontal(|ui| {
        if ui
            .selectable_label(
                simulation.seasonal_winter_enabled,
                "Winter / XMAS Event (-15% Cooling + Snow)",
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::ToggleSeasonalEvent);
        }
        if ui
            .selectable_label(simulation.sandbox_mode, "Sandbox / Creative Mode")
            .clicked()
        {
            state.pending_action = Some(UiAction::ToggleSandboxMode);
        }
    });
}

pub fn draw_settings_section7(
    ui: &mut egui::Ui,
    state: &mut UiState,
    simulation: &Simulation,
    config: &mut GameConfig,
) {
    ui.add(egui::Slider::new(&mut config.alerts_volume, 0.0..=1.0).text("Alerts volume"));
    ui.checkbox(&mut config.muted, "Mute all audio  [M]");

    ui.separator();
    ui.heading("MULTI-SLOT SAVES & IMPORT / EXPORT");
    ui.horizontal(|ui| {
        for slot in 1..=3_u8 {
            let exists = Simulation::slot_exists(slot);
            let label = if exists {
                format!("Slot {slot} (Saved)")
            } else {
                format!("Slot {slot} (Empty)")
            };
            if ui
                .selectable_label(config.active_save_slot == slot, label)
                .clicked()
            {
                config.active_save_slot = slot;
            }
        }
    });
    ui.horizontal(|ui| {
        if ui.button("SAVE TO SLOT").clicked() {
            state.pending_action = Some(UiAction::SaveSlot(config.active_save_slot));
        }
        if ui.button("LOAD SLOT").clicked() {
            state.pending_action = Some(UiAction::LoadSlot(config.active_save_slot));
        }
        if ui.button("EXPORT JSON").clicked() {
            if let Ok(json) = simulation.export_save_json() {
                state.save_json_buffer = json;
                state.notification = Some("Exported save JSON below.".to_owned());
            }
        }
        if ui.button("IMPORT JSON").clicked() {
            let json = state.save_json_buffer.clone();
            state.pending_action = Some(UiAction::ImportSaveJson(json));
        }
    });
    egui::ScrollArea::vertical()
        .id_salt("save_json_scroll")
        .max_height(60.0)
        .show(ui, |ui| {
            ui.text_edit_multiline(&mut state.save_json_buffer);
        });

    ui.separator();
    ui.heading("MOD / BALANCE PACK LOADER (mods/*.toml|json)");
    ui.label(format!("Active Pack: {}", simulation.balance_pack.name));
    ui.horizontal_wrapped(|ui| {
        if ui.button("Reset Standard Balance").clicked() {
            state.pending_action = Some(UiAction::ApplyBalancePack(BalancePack::default(), None));
        }
        for file in BalancePack::list_available() {
            if ui.button(format!("Load {file}")).clicked() {
                state.pending_action = Some(UiAction::LoadModFile(file));
            }
        }
    });

    ui.separator();
    if ui.button("REPLAY ONBOARDING TUTORIAL").clicked() {
        state.tutorial_step = Some(0);
        state.pending_action = Some(UiAction::CloseSettings);
    }
}

pub fn draw_tutorial_overlay(context: &Context, state: &mut UiState, config: &mut GameConfig) {
    let Some(step) = state.tutorial_step else {
        return;
    };
    let steps = [
        (
            "1 / 6 · Command Center HUD",
            "Track Cash, Net/s (hover for full Profit Breakdown), Valuation, TPS, and Speed Controls [Space / 1x / 2x / 4x] at the top.",
        ),
        (
            "2 / 6 · Global Network Map",
            "Pan with WASD or drag, zoom with the scroll wheel, and click any hub node (starting with Tokyo HQ) to inspect or build.",
        ),
        (
            "3 / 6 · Racks, Cooling & Power",
            "Add GPU Racks and Cooling Units inside your hub. Keep temps under 90°C and watch Dynamic Electricity Spot Prices!",
        ),
        (
            "4 / 6 · Renewables & Backups",
            "Build Solar, Wind, or SMRs to earn Green Rebates and avoid Carbon Tax, plus UPS Battery Banks to survive Global Blackouts.",
        ),
        (
            "5 / 6 · Contracts, Models & Research",
            "Accept Contracts for steady cash, train AI Models for API revenue, and unlock Technologies for massive multipliers.",
        ),
        (
            "6 / 6 · Prestige, Analytics & Shortcuts",
            "Check Analytics for 10-min rolling charts, Prestige at $1M valuation for Compute Shards, and press [F1] anytime for Shortcuts!",
        ),
    ];
    let (title, body) = steps[step.min(steps.len() - 1)];
    egui::Area::new("tutorial_spotlight".into())
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -24.0))
        .show(context, |ui| {
            egui::Frame::window(ui.style())
                .fill(Color32::from_rgba_unmultiplied(15, 18, 28, 245))
                .stroke(Stroke::new(1.5_f32, Color32::from_rgb(124, 58, 237)))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_max_width(480.0);
                    ui.label(
                        RichText::new(title)
                            .strong()
                            .color(Color32::from_rgb(196, 181, 253)),
                    );
                    ui.label(body);
                    ui.horizontal(|ui| {
                        if ui.button("Skip").clicked() {
                            state.tutorial_step = None;
                            config.tutorial_completed = true;
                        }
                        if step + 1 < steps.len() {
                            if ui.button("Next").clicked() {
                                state.tutorial_step = Some(step + 1);
                            }
                        } else if ui.button("Finish").clicked() {
                            state.tutorial_step = None;
                            config.tutorial_completed = true;
                        }
                    });
                });
        });
}

pub fn draw_shortcuts_modal(context: &Context, state: &mut UiState) {
    if !state.show_shortcuts_modal {
        return;
    }
    egui::Window::new("KEYBOARD SHORTCUTS  [F1]")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(context, |ui| {
            let bindings = [
                ("WASD / Arrow / Drag", "Pan world map"),
                ("Mouse Wheel", "Zoom in / out"),
                ("Home", "Reset camera to Tokyo HQ"),
                ("Space", "Pause / Resume simulation"),
                ("1 / 2 / 3", "Set 1x / 2x / 4x speed"),
                ("M", "Mute / Unmute all audio"),
                ("Ctrl+K", "Open the global command palette"),
                ("F1", "Toggle this Shortcuts sheet"),
                ("F3", "Toggle Performance Profiler"),
                ("F4", "Toggle VSync"),
                ("F12", "Save Screenshot"),
                ("F11 / Alt+Enter", "Toggle borderless fullscreen"),
                ("Esc", "Settings / Close modal"),
            ];
            egui::Grid::new("shortcuts_grid")
                .striped(true)
                .show(ui, |ui| {
                    for (key, desc) in bindings {
                        ui.label(
                            RichText::new(key)
                                .strong()
                                .color(Color32::from_rgb(34, 211, 238)),
                        );
                        ui.label(desc);
                        ui.end_row();
                    }
                });
            ui.separator();
            if ui.button("Close [F1 / Esc]").clicked() {
                state.show_shortcuts_modal = false;
            }
        });
}

pub fn draw_offline_summary_modal(context: &Context, state: &mut UiState) {
    let Some(summary) = state.offline_summary.clone() else {
        return;
    };
    egui::Window::new("WELCOME BACK · OFFLINE PROGRESS")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .show(context, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(9, 12, 21, 248))
                .stroke(Stroke::new(1.25_f32, Color32::from_rgb(124, 58, 237)))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_min_width(310.0);
                    ui.label(
                        RichText::new(format!(
                            "Time away: {}",
                            format_offline_duration(summary.elapsed_seconds)
                        ))
                        .color(Color32::from_rgb(181, 190, 207)),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Passive credits earned: +{}",
                            super::format_currency(summary.credits_earned)
                        ))
                        .strong()
                        .color(Color32::from_rgb(74, 222, 128)),
                    );
                    ui.label(
                        RichText::new(format!(
                            "Training time accumulated: +{}",
                            format_offline_duration(summary.training_seconds_gained.max(0.0) as u64)
                        ))
                        .color(Color32::from_rgb(34, 211, 238)),
                    );
                    ui.add_space(8.0);
                    if ui.button("CLAIM & CONTINUE").clicked() {
                        state.offline_summary = None;
                    }
                });
        });
}

fn format_offline_duration(seconds: u64) -> String {
    if seconds >= 3_600 {
        format!("{}h {}m", seconds / 3_600, (seconds / 60) % 60)
    } else if seconds >= 60 {
        format!("{}m {}s", seconds / 60, seconds % 60)
    } else {
        format!("{seconds}s")
    }
}

pub fn draw_snow_particles(context: &Context, simulation: &Simulation) {
    if !simulation.seasonal_winter_enabled {
        return;
    }
    let time = context.input(|i| i.time) as f32;
    let rect = context.screen_rect();
    let painter = context.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("winter_snow"),
    ));
    for i in 0..48 {
        let seed = i as f32;
        let x = ((seed * 137.5
            + time * (12.0 + (i % 5) as f32 * 4.0)
            + (time * 0.7 + seed).sin() * 18.0)
            % rect.width().max(1.0))
            + rect.left();
        let y = ((seed * 91.3 + time * (28.0 + (i % 4) as f32 * 9.0)) % rect.height().max(1.0))
            + rect.top();
        let radius = 1.4 + (i % 3) as f32 * 0.6;
        painter.circle_filled(
            Pos2::new(x, y),
            radius,
            Color32::from_rgba_unmultiplied(235, 245, 255, 130),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::format_offline_duration;

    #[test]
    fn offline_duration_uses_hours_and_minutes_for_long_sessions() {
        assert_eq!(format_offline_duration(23_527), "6h 32m");
        assert_eq!(format_offline_duration(47), "47s");
    }
}
