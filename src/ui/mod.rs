mod section7;
mod section8;
use std::collections::HashMap;

use egui::{Align, Color32, Context, Layout, Pos2, RichText, Sense, Stroke, Vec2};
use section7::HubSortColumn;

use crate::{
    ai_runtime::AiStatus,
    config::{ColorblindMode, DisplayMode, FpsCap, GameConfig, GraphicsApi, Resolution, Theme},
    render::{MapNodeLabel, MapOverlay, NodeHealth, RendererInfo},
    sim::{
        economy_events::{BalancePack, BoostKind, OfflineSummary, PrestigePerkKind},
        BuildingKind, Contract, CoolingTier, DatasetQuality, ExecutiveRole, FineTuneSpecialization,
        HardwarePurchase, ModelArchitecture, ModelCapability, ModelDraft, ModelKind,
        ModelQuantization, ModelRecord, ModelStatus, OverclockProfile, PrCampaign, ProjectKind,
        RackSpecialization, RegionId, RenewableKind, ResearchNodeStatus, RivalDifficulty,
        ScenarioKind, Simulation, StaffKind, StaffRarity, TechBranch, TechKind,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GameScreen {
    MainMenu,
    Playing,
    Settings,
}

#[derive(Clone, Debug)]
struct ToastMessage {
    text: String,
    age_seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationTab {
    Infrastructure,
    Models,
    Tech,
    Market,
    Contracts,
    Consortium,
    Staff,
    Auction,
    Leaders,
    Updates,
    Analytics,
    Badges,
    Shop,
}

#[derive(Clone, Copy)]
pub(super) enum UiIcon {
    Infrastructure,
    Models,
    Tech,
    Market,
    Contracts,
    Consortium,
    Staff,
    Auction,
    Leaders,
    Updates,
    Analytics,
    Badges,
    Shop,
    Pause,
    Play,
    Volume,
    Muted,
    Settings,
    Help,
    Home,
    Menu,
    ChevronLeft,
    ChevronRight,
    Brand,
}

impl NavigationTab {
    const ALL: [(Self, UiIcon, &'static str); 13] = [
        (
            Self::Infrastructure,
            UiIcon::Infrastructure,
            "Infrastructure",
        ),
        (Self::Models, UiIcon::Models, "Models"),
        (Self::Tech, UiIcon::Tech, "Tech"),
        (Self::Market, UiIcon::Market, "Market"),
        (Self::Contracts, UiIcon::Contracts, "Contracts"),
        (Self::Consortium, UiIcon::Consortium, "Consortium"),
        (Self::Staff, UiIcon::Staff, "Staff"),
        (Self::Auction, UiIcon::Auction, "Auction"),
        (Self::Leaders, UiIcon::Leaders, "Leaders"),
        (Self::Updates, UiIcon::Updates, "Updates"),
        (Self::Analytics, UiIcon::Analytics, "Analytics"),
        (Self::Badges, UiIcon::Badges, "Badges"),
        (Self::Shop, UiIcon::Shop, "Shop"),
    ];

    fn title(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(tab, _, _)| *tab == self)
            .map(|(_, _, title)| *title)
            .unwrap_or("Infrastructure")
    }
}

#[derive(Clone, Debug)]
pub enum UiAction {
    NewGame,
    Continue,
    OpenSettings,
    CloseSettings,
    ToggleVsync,
    SetGraphicsApi(GraphicsApi),
    FocusNode(RegionId),
    ToggleDataCenterPlacement,
    BuildDataCenterAt(f64, f64),
    RequestAdvisor(String),
    RequestRivalQuote(usize),
    UnlockNode(RegionId),
    Build(RegionId, BuildingKind),
    UpgradeRack(RegionId, usize),
    UpgradeAllRacks(RegionId),
    UpgradeAsicFoundry(RegionId),
    SetRackSpecialization(RegionId, RackSpecialization),
    SetIndividualRackSpecialization(RegionId, usize, RackSpecialization),
    SetOverclock(RegionId, OverclockProfile),
    UpgradePsu(RegionId),
    AddBackupBank(RegionId),
    BuildRenewable(RegionId, RenewableKind),
    UpgradeCooling(RegionId),
    ExpandFloor(RegionId),
    UpgradeRedundancy(RegionId),
    UpgradeInterconnect(RegionId),
    UpgradeFiber(RegionId),
    ActivateRegionalIncentive(RegionId),
    BuildSubseaCable(RegionId, RegionId),
    UpgradeSecurity(RegionId),
    Decommission(RegionId, BuildingKind),
    AutoBalanceCooling(RegionId),
    Save,
    Load,
    AcceptContract(usize),
    StartTraining(ModelKind, f32),
    CreateModel(ModelDraft),
    RollbackModel(u64),
    TuneModel(u64),
    SetModelHosting(u64, bool),
    SetModelOpenSource(u64, bool),
    SetModelQuantization(u64, ModelQuantization),
    SetModelPrice(u64, f32),
    UpgradeModelContext(u64),
    EvaluateModelSafety(u64),
    FineTuneModel(u64, FineTuneSpecialization),
    DistillModel(u64),
    RunModelRlhf(u64),
    ArchiveModel(u64),
    QueueResearch(TechKind),
    CancelResearch(usize),
    SetResearchFunding(f32),
    HireStaff(StaffKind),
    HireCandidate(u64),
    AssignStaff(u64, Option<RegionId>),
    AssignExecutive(u64, Option<ExecutiveRole>),
    SetStaffSalary(f32),
    SetStaffCrunch(bool),
    SetStaffAcademy(bool),
    SetStaffAutoRecruit(bool),
    UpgradeStaffOffice,
    LayOffStaff(u64),
    RefreshCandidates,
    ConfigureContractAutoAccept(bool, f64, u8),
    PinContractHud(bool),
    ClaimBlackBoxGrant,
    StartConsortiumProject(ProjectKind),
    Prestige,
    SetMarketPrice(f32),
    SetRivalDifficulty(RivalDifficulty),
    BidMarketContract(usize),
    RespondToPoach(bool),
    CounterPoach(usize),
    AcquireRival(usize),
    StartComputeAlliance(usize),
    StartJointVenture(usize),
    LaunchPrCampaign(PrCampaign),
    InvestInRival(usize, f64),
    BuyBackEquity(f64),
    BidChipAuction,
    SetSimSpeed(f32),
    ToggleMute,
    BuyBoost(BoostKind),
    ActivateBoost(BoostKind),
    RedeemPromoCode(String),
    TakeLoan(f64),
    RepayLoan(f64),
    BuyPrestigePerk(PrestigePerkKind),
    ToggleSeasonalEvent,
    ToggleSandboxMode,
    SaveSlot(u8),
    LoadSlot(u8),
    ImportSaveJson(String),
    ApplyBalancePack(BalancePack, Option<String>),
    LoadModFile(String),
    OpenShortcuts,
    ToggleGovernor(RegionId),
    SaveBlueprint(RegionId, String),
    ApplyBlueprint(RegionId, usize),
    TogglePowerArbitrage,
    RollingUpgradeRack(RegionId),
    UnlockOrbitalDc,
    AddOrbitalRack,
    UnlockUnderseaDc,
    AddUnderseaPod,
    AgiCrisisAction(bool),
    StartScenario(ScenarioKind),
    SetBranding(String, RegionId, [u8; 3], String),
    DismissBoardReport,
    Quit,
}

pub struct UiState {
    pub screen: GameScreen,
    return_to: GameScreen,
    pub profiler_visible: bool,
    pub pending_action: Option<UiAction>,
    pub map_overlay: MapOverlay,
    selected_node: Option<RegionId>,
    active_tab: Option<NavigationTab>,
    pub notification: Option<String>,
    pub notification_history: Vec<String>,
    toasts: Vec<ToastMessage>,
    world_popups: Vec<FloatingWorldPopup>,
    pub screenshot_mode: bool,
    pub data_center_placement_mode: bool,
    pub placement_preview: Option<(bool, String)>,
    pub build_site_context: Option<BuildSiteContext>,
    pub advisor_open: bool,
    pub advisor_prompt: String,
    pub advisor_loading: bool,
    pub advisor_status: AiStatus,
    pub rivals_status: AiStatus,
    pub advisor_message: Option<String>,
    pub rival_quotes: HashMap<usize, String>,
    sidebar_collapsed: bool,
    command_palette_open: bool,
    command_query: String,
    frame_time_history: Vec<f32>,
    training_allocation: f32,
    model_draft: ModelDraft,
    selected_model_id: Option<u64>,
    selected_model_price: f32,
    selected_quantization: ModelQuantization,
    fine_tune_specialization: FineTuneSpecialization,
    hardware_node: Option<RegionId>,
    rack_specialization_draft: RackSpecialization,
    single_rack_specialization_draft: RackSpecialization,
    overclock_draft: OverclockProfile,
    renewable_draft: RenewableKind,
    cable_destination: RegionId,
    rack_index_draft: usize,
    pub sim_speed: f32,
    pub show_shortcuts_modal: bool,
    pub tutorial_step: Option<usize>,
    pub offline_summary: Option<OfflineSummary>,
    pub promo_code_input: String,
    pub save_json_buffer: String,
    pub hub_sort_col: HubSortColumn,
    pub hub_sort_asc: bool,
    pub ui_click_triggered: bool,
    pub blueprint_name_draft: String,
    pub brand_name_draft: String,
    pub brand_hq_draft: RegionId,
    pub brand_color_draft: [u8; 3],
    pub brand_emblem_draft: String,
}

#[derive(Clone, Debug)]
pub struct BuildSiteContext {
    pub latitude: f64,
    pub longitude: f64,
    pub position: egui::Pos2,
    pub can_build: bool,
    pub reason: String,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            screen: GameScreen::MainMenu,
            return_to: GameScreen::MainMenu,
            profiler_visible: false,
            pending_action: None,
            map_overlay: MapOverlay::Overview,
            selected_node: None,
            active_tab: None,
            notification: None,
            notification_history: Vec::new(),
            toasts: Vec::new(),
            world_popups: Vec::new(),
            screenshot_mode: false,
            data_center_placement_mode: false,
            placement_preview: None,
            build_site_context: None,
            advisor_open: false,
            advisor_prompt: String::new(),
            advisor_loading: false,
            advisor_status: AiStatus::Offline("Advisor status pending.".to_owned()),
            rivals_status: AiStatus::Starting("Loading the rival model.".to_owned()),
            advisor_message: None,
            rival_quotes: HashMap::new(),
            sidebar_collapsed: false,
            command_palette_open: false,
            command_query: String::new(),
            frame_time_history: Vec::new(),
            training_allocation: 0.25,
            model_draft: ModelDraft::default(),
            selected_model_id: None,
            selected_model_price: 20.0,
            selected_quantization: ModelQuantization::Fp16,
            fine_tune_specialization: FineTuneSpecialization::Healthcare,
            hardware_node: None,
            rack_specialization_draft: RackSpecialization::Inference,
            single_rack_specialization_draft: RackSpecialization::Inference,
            overclock_draft: OverclockProfile::Balanced,
            renewable_draft: RenewableKind::SolarArray,
            cable_destination: RegionId::Europe,
            rack_index_draft: 0,
            sim_speed: 1.0,
            show_shortcuts_modal: false,
            tutorial_step: None,
            offline_summary: None,
            promo_code_input: String::new(),
            save_json_buffer: String::new(),
            hub_sort_col: HubSortColumn::NetPerSec,
            hub_sort_asc: false,
            ui_click_triggered: false,
            blueprint_name_draft: "Standard Pod".to_owned(),
            brand_name_draft: "GLOBAL AI".to_owned(),
            brand_hq_draft: RegionId::TokyoHq,
            brand_color_draft: [124, 58, 237],
            brand_emblem_draft: "◆".to_owned(),
        }
    }
}

impl UiState {
    pub fn escape(&mut self) {
        match self.screen {
            GameScreen::Settings => self.close_settings(),
            GameScreen::Playing => self.open_settings(),
            GameScreen::MainMenu => {}
        }
    }

    pub fn open_settings(&mut self) {
        self.return_to = self.screen;
        self.screen = GameScreen::Settings;
    }

    pub fn toggle_command_palette(&mut self) {
        self.command_palette_open = !self.command_palette_open;
        if self.command_palette_open {
            self.command_query.clear();
            self.show_shortcuts_modal = false;
        }
    }

    pub fn close_command_palette(&mut self) -> bool {
        if self.command_palette_open {
            self.command_palette_open = false;
            true
        } else {
            false
        }
    }

    pub fn close_settings(&mut self) {
        self.screen = self.return_to;
    }

    pub fn select_node(&mut self, id: RegionId) {
        self.selected_node = Some(id);
        self.active_tab = None;
    }

    pub fn show_world_popup(&mut self, region: RegionId, text: String, color: [u8; 3]) {
        self.world_popups.push(FloatingWorldPopup {
            region,
            text,
            color,
            age_seconds: 0.0,
        });
        if self.world_popups.len() > 12 {
            self.world_popups.remove(0);
        }
    }

    pub fn advance_world_popups(&mut self, delta_seconds: f32) {
        let delta = delta_seconds.max(0.0);
        for popup in &mut self.world_popups {
            popup.age_seconds += delta;
        }
        self.world_popups.retain(|popup| popup.age_seconds < 3.0);
    }

    pub fn add_toast(&mut self, message: impl Into<String>) {
        self.toasts.push(ToastMessage {
            text: message.into(),
            age_seconds: 0.0,
        });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn advance_toasts(&mut self, delta_seconds: f32) {
        for toast in &mut self.toasts {
            toast.age_seconds += delta_seconds.max(0.0);
        }
        self.toasts.retain(|toast| toast.age_seconds < 5.0);
    }
}

struct FloatingWorldPopup {
    region: RegionId,
    text: String,
    color: [u8; 3],
    age_seconds: f32,
}

pub fn draw(
    context: &Context,
    state: &mut UiState,
    simulation: &Simulation,
    config: &mut GameConfig,
    renderer: &RendererInfo,
    hovered_node: Option<RegionId>,
    map_labels: &[MapNodeLabel],
    fps: f32,
    frame_ms: f32,
) {
    context.set_zoom_factor(config.ui_scale);
    let accent = if simulation.branding.accent_rgb != [124, 58, 237] {
        Color32::from_rgb(
            simulation.branding.accent_rgb[0],
            simulation.branding.accent_rgb[1],
            simulation.branding.accent_rgb[2],
        )
    } else {
        Color32::from_rgb(
            config.theme.accent()[0],
            config.theme.accent()[1],
            config.theme.accent()[2],
        )
    };
    let mut visuals = egui::Visuals::dark();
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke.color = accent;
    visuals.widgets.active.bg_fill = accent;
    visuals.hyperlink_color = accent;
    if config.theme == Theme::HighContrast {
        visuals.override_text_color = Some(Color32::WHITE);
    }
    context.set_visuals(visuals);
    context.style_mut(|style| {
        style.visuals.window_fill = Color32::from_rgb(8, 10, 15);
        style.visuals.panel_fill = Color32::from_rgb(8, 10, 15);
        style.visuals.selection.bg_fill = accent;
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    });

    if state.screenshot_mode {
        return;
    }
    state.frame_time_history.push(frame_ms.clamp(0.0, 100.0));
    if state.frame_time_history.len() > 72 {
        state.frame_time_history.remove(0);
    }

    match state.screen {
        GameScreen::MainMenu => draw_main_menu(context, state, simulation),
        GameScreen::Playing => {
            section7::draw_snow_particles(context, simulation);
            draw_command_center(context, state, simulation, config);
            draw_node_labels(context, map_labels, config.colorblind_mode);
            draw_world_popups(context, state, map_labels);
            draw_hover_tooltip(context, simulation, hovered_node);
            draw_pinned_contract(context, simulation);
            draw_pinned_training(context, simulation, config);
            if tutorial_overlay_visible(state) {
                section7::draw_tutorial_overlay(context, state, config);
            }
            section7::draw_offline_summary_modal(context, state);
            section8::draw_agi_crisis_modal(context, state, simulation);
            section8::draw_board_report_modal(context, state, simulation);
            draw_data_center_cursor(context, state);
            draw_placement_banner(context, state);
        }
        GameScreen::Settings => draw_settings(context, state, config, simulation),
    }
    if state.screen == GameScreen::Playing {
        draw_command_palette(context, state, simulation);
    }
    if matches!(state.screen, GameScreen::Playing | GameScreen::MainMenu) {
        draw_advisor_panel(context, state);
    }
    section7::draw_shortcuts_modal(context, state);
    if context.input(|i| i.pointer.any_released()) && context.wants_pointer_input() {
        state.ui_click_triggered = true;
    }

    fn draw_world_popups(context: &Context, state: &UiState, map_labels: &[MapNodeLabel]) {
        let painter = context.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("floating_world_text"),
        ));
        for popup in &state.world_popups {
            let Some(label) = map_labels
                .iter()
                .find(|label| label.id == popup.region && label.rival.is_none())
            else {
                continue;
            };
            let fade = (1.0 - popup.age_seconds / 3.0).clamp(0.0, 1.0);
            let position = egui::pos2(
                label.screen_position[0],
                label.screen_position[1] - 16.0 - popup.age_seconds * 12.0,
            );
            painter.text(
                position,
                egui::Align2::CENTER_BOTTOM,
                &popup.text,
                egui::FontId::proportional(14.0),
                Color32::from_rgba_unmultiplied(
                    popup.color[0],
                    popup.color[1],
                    popup.color[2],
                    (fade * 255.0) as u8,
                ),
            );
        }
    }

    if state.profiler_visible {
        egui::Window::new("SYSTEM PROFILER")
            .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-18.0, 76.0))
            .collapsible(false)
            .resizable(false)
            .show(context, |ui| {
                ui.label(format!("FPS: {fps:.0}"));
                ui.label(format!("Frame: {frame_ms:.2} ms"));
                ui.label(format!("GPU: {}", renderer.adapter_name));
                ui.label(format!("API: {:?}", renderer.api));
                ui.label(format!("Present: {}", renderer.present_mode));
                ui.label("VRAM: unavailable from wgpu");
                ui.label(format!("Draw calls: {}", renderer.draw_calls));
                ui.label(format!("Entities: {}", renderer.entity_count));
                draw_frame_time_graph(ui, &state.frame_time_history);
            });
    }

    if state.screen == GameScreen::Playing {
        draw_notification_toasts(context, state);
        draw_build_site_context_menu(context, state);
    }
}

fn draw_command_palette(context: &Context, state: &mut UiState, simulation: &Simulation) {
    if !state.command_palette_open {
        return;
    }
    egui::Window::new("COMMAND PALETTE  ·  Ctrl+K")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 86.0))
        .show(context, |ui| {
            ui.set_min_width(420.0);
            ui.text_edit_singleline(&mut state.command_query);
            let query = state.command_query.to_ascii_lowercase();
            egui::ScrollArea::vertical()
                .max_height(360.0)
                .show(ui, |ui| {
                    ui.weak("HUBS");
                    for id in RegionId::ALL {
                        let name = id.spec().name;
                        if query.is_empty() || name.to_ascii_lowercase().contains(&query) {
                            if ui.selectable_label(false, name).clicked() {
                                state.pending_action = Some(UiAction::FocusNode(id));
                                state.command_palette_open = false;
                            }
                        }
                    }
                    ui.separator();
                    ui.weak("TECHNOLOGY");
                    for technology in TechKind::ALL {
                        if query.is_empty()
                            || technology.name().to_ascii_lowercase().contains(&query)
                        {
                            if ui.selectable_label(false, technology.name()).clicked() {
                                state.active_tab = Some(NavigationTab::Tech);
                                state.selected_node = None;
                                state.command_palette_open = false;
                            }
                        }
                    }
                    ui.separator();
                    ui.weak("MODELS");
                    for model in &simulation.model_lab.models {
                        if !model.archived
                            && (query.is_empty()
                                || model.draft.name.to_ascii_lowercase().contains(&query))
                            && ui
                                .selectable_label(
                                    state.selected_model_id == Some(model.id),
                                    &model.draft.name,
                                )
                                .clicked()
                        {
                            state.active_tab = Some(NavigationTab::Models);
                            state.selected_model_id = Some(model.id);
                            state.command_palette_open = false;
                        }
                    }
                    ui.separator();
                    ui.weak("RIVALS");
                    for rival in simulation.rivals.iter().filter(|rival| rival.active) {
                        if query.is_empty() || rival.name.to_ascii_lowercase().contains(&query) {
                            if ui.selectable_label(false, &rival.name).clicked() {
                                state.pending_action =
                                    Some(UiAction::FocusNode(rival.headquarters));
                                state.command_palette_open = false;
                            }
                        }
                    }
                });
            ui.separator();
            if ui.button("Close  ·  Esc").clicked() {
                state.command_palette_open = false;
            }
        });
}

fn draw_notification_toasts(context: &Context, state: &UiState) {
    if state.toasts.is_empty() {
        return;
    }
    egui::Area::new("notification_toast_stack".into())
        .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -16.0))
        .show(context, |ui| {
            ui.vertical(|ui| {
                for toast in state.toasts.iter().rev() {
                    let color = if toast.text.to_ascii_lowercase().contains("overheat")
                        || toast.text.to_ascii_lowercase().contains("trip")
                    {
                        Color32::from_rgb(248, 113, 113)
                    } else if toast.text.to_ascii_lowercase().contains("contract") {
                        Color32::from_rgb(74, 222, 128)
                    } else if toast.text.to_ascii_lowercase().contains("rival") {
                        Color32::from_rgb(251, 191, 36)
                    } else if toast.text.to_ascii_lowercase().contains("research") {
                        Color32::from_rgb(34, 211, 238)
                    } else {
                        Color32::from_rgb(196, 181, 253)
                    };
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(9, 12, 20, 238))
                        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.75)))
                        .corner_radius(6.0)
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_max_width(300.0);
                            ui.label(RichText::new(&toast.text).color(color));
                            ui.add(
                                egui::ProgressBar::new(
                                    ((5.0 - toast.age_seconds) / 5.0).clamp(0.0, 1.0),
                                )
                                .desired_width(270.0)
                                .fill(color),
                            );
                        });
                    ui.add_space(4.0);
                }
            });
        });
}

fn draw_build_site_context_menu(context: &Context, state: &mut UiState) {
    let Some(site) = state.build_site_context.clone() else {
        return;
    };
    let screen = context.screen_rect();
    let position = clamp_build_menu_position(site.position, screen);
    egui::Area::new("build_data_center_context_menu".into())
        .fixed_pos(position)
        .constrain(true)
        .order(egui::Order::Foreground)
        .show(context, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(9, 12, 20))
                .stroke(Stroke::new(1.2_f32, Color32::from_rgb(34, 211, 238)))
                .corner_radius(8.0)
                .inner_margin(egui::Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(250.0);
                    ui.label(
                        RichText::new("DATA CENTER SITE")
                            .strong()
                            .color(Color32::from_rgb(34, 211, 238)),
                    );
                    ui.label(format!(
                        "{:.2}° lat · {:.2}° lon",
                        site.latitude, site.longitude
                    ));
                    ui.colored_label(
                        if site.can_build {
                            Color32::from_rgb(74, 222, 128)
                        } else {
                            Color32::from_rgb(248, 113, 113)
                        },
                        &site.reason,
                    );
                    if ui
                        .add_enabled(
                            site.can_build,
                            egui::Button::new(format!(
                                "BUILD HERE · ${:.0}",
                                crate::sim::DATA_CENTER_BUILD_COST
                            )),
                        )
                        .clicked()
                    {
                        state.pending_action =
                            Some(UiAction::BuildDataCenterAt(site.latitude, site.longitude));
                        state.build_site_context = None;
                    }
                    if ui.button("Cancel").clicked() {
                        state.build_site_context = None;
                    }
                });
        });
}

fn clamp_build_menu_position(position: egui::Pos2, screen: egui::Rect) -> egui::Pos2 {
    let margin = 8.0;
    let menu_size = egui::vec2(280.0, 170.0);
    egui::pos2(
        position.x.clamp(
            screen.left() + margin,
            (screen.right() - menu_size.x - margin).max(screen.left() + margin),
        ),
        position.y.clamp(
            screen.top() + 72.0,
            (screen.bottom() - menu_size.y - margin).max(screen.top() + 72.0),
        ),
    )
}

fn draw_main_menu(context: &Context, state: &mut UiState, simulation: &Simulation) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(Color32::TRANSPARENT))
        .show(context, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(100.0);
                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(8, 10, 18, 185))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(34, 211, 238)))
                    .corner_radius(14.0)
                    .inner_margin(egui::Margin::same(28))
                    .show(ui, |ui| {
                        ui.set_min_width(420.0);
                        ui.label(
                            RichText::new("GLOBAL AI COMMAND CENTER")
                                .size(32.0)
                                .strong()
                                .color(Color32::from_rgb(167, 110, 255)),
                        );
                        ui.label(
                            RichText::new("OPERATE A PLANET-SCALE COMPUTE NETWORK")
                                .size(13.0)
                                .color(Color32::from_rgb(150, 163, 185)),
                        );
                        ui.add_space(34.0);
                        if menu_button(ui, "NEW EMPIRE") {
                            state.pending_action = Some(UiAction::NewGame);
                        }
                        if menu_button(ui, "CONTINUE") {
                            state.pending_action = Some(UiAction::Continue);
                        }
                        ui.label(
                            RichText::new(format!(
                                "{} data center{} · {} AI rivals",
                                simulation.player_data_center_count(),
                                if simulation.player_data_center_count() == 1 {
                                    ""
                                } else {
                                    "s"
                                },
                                simulation.rivals.len()
                            ))
                            .size(12.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                        if menu_button(ui, "SETTINGS") {
                            state.pending_action = Some(UiAction::OpenSettings);
                        }
                        if menu_button(ui, "QUIT") {
                            state.pending_action = Some(UiAction::Quit);
                        }
                        ui.add_space(18.0);
                        ui.label(format!(
                            "Tokyo HQ  ·  ${:.0} credits  ·  {:.0} tokens / sec",
                            simulation.credits,
                            simulation.tokens_per_second()
                        ));
                        ui.separator();
                        ui.label(
                            RichText::new("LOCAL AI SYSTEMS")
                                .strong()
                                .color(Color32::from_rgb(167, 110, 255)),
                        );
                        draw_model_status(ui, "ADVISOR", &state.advisor_status);
                        draw_model_status(ui, "RIVALS", &state.rivals_status);
                        if ui
                            .add_sized(
                                [ui.available_width(), 34.0],
                                egui::Button::new(
                                    RichText::new(if state.advisor_open {
                                        "CLOSE AI ADVISOR"
                                    } else {
                                        "OPEN AI ADVISOR CHAT"
                                    })
                                    .strong(),
                                )
                                .fill(Color32::from_rgb(66, 39, 103)),
                            )
                            .clicked()
                        {
                            state.advisor_open = !state.advisor_open;
                        }
                        ui.label(
                            RichText::new(
                                "Continue your network to manage hubs, rivals, contracts, and infrastructure.",
                            )
                            .size(11.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                    });
            });
        });
}

fn draw_model_status(ui: &mut egui::Ui, role: &str, status: &AiStatus) {
    let (label, color) = model_status_label(role, status);
    ui.colored_label(color, label);
}

fn model_status_label(role: &str, status: &AiStatus) -> (String, Color32) {
    match status {
        AiStatus::Live(device) => (
            format!("{role}: LIVE · {}", device.label()),
            Color32::from_rgb(74, 222, 128),
        ),
        AiStatus::Starting(_) => (format!("{role}: LOADING"), Color32::from_rgb(251, 191, 36)),
        AiStatus::Offline(_) => (
            format!("{role}: OFFLINE · rules fallback"),
            Color32::from_rgb(251, 191, 36),
        ),
    }
}

fn draw_command_center(
    context: &Context,
    state: &mut UiState,
    simulation: &Simulation,
    config: &GameConfig,
) {
    egui::TopBottomPanel::top("command_hud")
        .frame(
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(5, 6, 10, 232))
                .inner_margin(egui::Margin::symmetric(12, 8)),
        )
        .show(context, |ui| {
            ui.horizontal_wrapped(|ui| {
                pill(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                        paint_vector_icon(
                            ui.painter(),
                            rect.center(),
                            brand_icon(&simulation.branding.emblem),
                            Color32::from_rgb(
                                simulation.branding.accent_rgb[0],
                                simulation.branding.accent_rgb[1],
                                simulation.branding.accent_rgb[2],
                            ),
                            16.0,
                        );
                        ui.label(
                            RichText::new(format!(
                                "{}  /  {}",
                                simulation.branding.company_name,
                                simulation.branding.hq_city.spec().name.to_uppercase()
                            ))
                            .strong()
                            .color(Color32::from_rgb(189, 148, 255)),
                        );
                    });
                });
                stat_pill(
                    ui,
                    "CASH",
                    &format_currency(simulation.credits),
                    Color32::WHITE,
                );
                pill(ui, |ui| {
                    let resp = ui
                        .vertical(|ui| {
                            ui.label(RichText::new("NET / SEC").size(9.0).color(Color32::GRAY));
                            ui.label(
                                RichText::new(format!(
                                    "${:+.2}",
                                    simulation.net_income_per_second()
                                ))
                                .strong()
                                .color(Color32::from_rgb(74, 222, 128)),
                            );
                        })
                        .response;
                    resp.on_hover_ui(|ui| {
                        section7::draw_profit_breakdown_tooltip(ui, simulation);
                    });
                });
                stat_pill(
                    ui,
                    "VALUATION",
                    &format_currency(simulation.valuation()),
                    Color32::from_rgb(251, 191, 36),
                );
                stat_pill(
                    ui,
                    "TOKENS / SEC",
                    &format_compact_count(simulation.tokens_per_second()),
                    Color32::from_rgb(34, 211, 238),
                );
                stat_pill(
                    ui,
                    "DATA CENTERS",
                    &format!(
                        "{} / {}",
                        simulation.player_data_center_count(),
                        crate::sim::MAX_DATA_CENTERS_PER_CORP
                    ),
                    Color32::from_rgb(34, 211, 238),
                );
                let placement_label = if state.data_center_placement_mode {
                    "CANCEL PLACEMENT".to_owned()
                } else {
                    format!(
                        "BUILD DATA CENTER · ${:.0}",
                        crate::sim::DATA_CENTER_BUILD_COST
                    )
                };
                let placement_button = egui::Button::new(
                    RichText::new(placement_label)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(if state.data_center_placement_mode {
                    Color32::from_rgb(12, 105, 87)
                } else {
                    Color32::from_rgb(66, 39, 103)
                });
                if ui
                    .add_enabled(
                        state.data_center_placement_mode
                            || simulation.player_data_center_count()
                                < crate::sim::MAX_DATA_CENTERS_PER_CORP,
                        placement_button,
                    )
                    .clicked()
                {
                    state.pending_action = Some(UiAction::ToggleDataCenterPlacement);
                }
                let advisor_button =
                    egui::Button::new(RichText::new("AI ADVISOR").strong().color(Color32::WHITE))
                        .fill(if state.advisor_open {
                            Color32::from_rgb(75, 42, 115)
                        } else {
                            Color32::from_rgb(42, 32, 67)
                        });
                if ui.add(advisor_button).clicked() {
                    state.advisor_open = !state.advisor_open;
                }
                pill(ui, |ui| {
                    let pause_icon = if state.sim_speed == 0.0 {
                        UiIcon::Play
                    } else {
                        UiIcon::Pause
                    };
                    if icon_button(
                        ui,
                        pause_icon,
                        if state.sim_speed == 0.0 {
                            "Resume"
                        } else {
                            "Pause"
                        },
                    )
                    .clicked()
                    {
                        state.pending_action =
                            Some(UiAction::SetSimSpeed(if state.sim_speed == 0.0 {
                                1.0
                            } else {
                                0.0
                            }));
                    }
                    for (label, speed) in [("1x", 1.0_f32), ("2x", 2.0), ("4x", 4.0)] {
                        let active = (state.sim_speed - speed).abs() < 0.05;
                        if ui.selectable_label(active, label).clicked() {
                            state.pending_action = Some(UiAction::SetSimSpeed(speed));
                        }
                    }
                });
                if icon_button(
                    ui,
                    if config.muted {
                        UiIcon::Muted
                    } else {
                        UiIcon::Volume
                    },
                    if config.muted {
                        "Unmute audio"
                    } else {
                        "Mute audio"
                    },
                )
                .clicked()
                {
                    state.pending_action = Some(UiAction::ToggleMute);
                }
                if icon_button(ui, UiIcon::Help, "Keyboard shortcuts").clicked() {
                    state.pending_action = Some(UiAction::OpenShortcuts);
                }
                if icon_button(ui, UiIcon::Settings, "Settings").clicked() {
                    state.pending_action = Some(UiAction::OpenSettings);
                }
                if simulation.global_blackout_seconds > 0.0 {
                    stat_pill(
                        ui,
                        "BLACKOUT",
                        &format!("{:.0}s", simulation.global_blackout_seconds),
                        Color32::from_rgb(248, 113, 113),
                    );
                }
                if simulation.solar_storm_seconds > 0.0 {
                    stat_pill(
                        ui,
                        "SOLAR STORM",
                        &format!("{:.0}s", simulation.solar_storm_seconds),
                        Color32::from_rgb(251, 146, 60),
                    );
                }
                if simulation.macro_cycle != crate::sim::MacroCycle::Normal {
                    stat_pill(
                        ui,
                        "MACRO",
                        simulation.macro_cycle.name(),
                        Color32::from_rgb(196, 181, 253),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    pill(ui, |ui| {
                        ui.label(
                            RichText::new(format!(
                                "SERVER STATUS  {} / 7  •  +{:.0}% NET",
                                simulation.active_nodes(),
                                simulation.net_bonus_percent()
                            ))
                            .color(Color32::from_rgb(74, 222, 128)),
                        );
                        ui.label(
                            RichText::new(format!("{:.0}% UPTIME", uptime_percent(simulation)))
                                .size(9.0)
                                .color(Color32::from_rgb(150, 163, 185)),
                        );
                    });
                });
            });
        });

    draw_navigation(context, state, simulation);
    draw_selected_node(context, state, simulation);
    egui::Area::new("map_mode".into())
        .anchor(egui::Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
        .show(context, |ui| {
            pill(ui, |ui| {
                if icon_button(ui, UiIcon::Home, "Re-center on Tokyo HQ · Home").clicked() {
                    state.pending_action = Some(UiAction::FocusNode(RegionId::TokyoHq));
                }
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                paint_vector_icon(
                    ui.painter(),
                    icon_rect.center(),
                    UiIcon::Menu,
                    Color32::from_rgb(180, 190, 205),
                    13.0,
                );
                egui::ComboBox::from_id_salt("map_overlay")
                    .selected_text(format!("MODES  /  {}", overlay_name(state.map_overlay)))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut state.map_overlay,
                            MapOverlay::Overview,
                            "Overview",
                        );
                        ui.selectable_value(
                            &mut state.map_overlay,
                            MapOverlay::ThermalPower,
                            "Thermal Heatmap",
                        );
                        ui.selectable_value(
                            &mut state.map_overlay,
                            MapOverlay::FiberLatency,
                            "Latency Mesh",
                        );
                        ui.selectable_value(
                            &mut state.map_overlay,
                            MapOverlay::DemandHeatmap,
                            "Demand Density",
                        );
                        ui.selectable_value(
                            &mut state.map_overlay,
                            MapOverlay::PowerGrid,
                            "Power Grid",
                        );
                        ui.selectable_value(
                            &mut state.map_overlay,
                            MapOverlay::MarketShare,
                            "Market Share",
                        );
                    });
            });
        });
    if state.tutorial_step.is_none() && state.offline_summary.is_none() {
        draw_hub_quick_jump(context, state, simulation);
    }
}

fn draw_advisor_panel(context: &Context, state: &mut UiState) {
    if !state.advisor_open {
        return;
    }

    let mut is_open = state.advisor_open;
    let screen = context.screen_rect();
    egui::Window::new("AI OPERATIONS ADVISOR")
        .id(egui::Id::new("ai_operations_advisor"))
        .open(&mut is_open)
        .collapsible(false)
        .default_pos(egui::pos2((screen.width() - 390.0).max(12.0), 86.0))
        .default_width(360.0)
        .show(context, |ui| {
            match &state.advisor_status {
                AiStatus::Live(device) => {
                    ui.colored_label(
                        Color32::from_rgb(74, 222, 128),
                        format!("LIVE {} · advisor.gguf", device.label()),
                    );
                }
                AiStatus::Starting(reason) => {
                    ui.colored_label(
                        Color32::from_rgb(251, 191, 36),
                        "LOADING IN-PROCESS LLM · advisor.gguf",
                    );
                    ui.label(reason);
                }
                AiStatus::Offline(reason) => {
                    ui.colored_label(Color32::from_rgb(251, 191, 36), "OFFLINE STRATEGY ADVISOR");
                    ui.label(reason);
                }
            }
            ui.separator();
            ui.label("Ask for an operational recommendation.");
            let prompt_response = ui.add(
                egui::TextEdit::singleline(&mut state.advisor_prompt)
                    .hint_text("How should I expand my network?")
                    .desired_width(f32::INFINITY),
            );
            let submit_on_enter = prompt_response.lost_focus()
                && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let ask_clicked = ui
                .add_enabled(
                    !state.advisor_loading && !state.advisor_prompt.trim().is_empty(),
                    egui::Button::new(if state.advisor_loading {
                        "ASKING..."
                    } else {
                        "ASK ADVISOR"
                    }),
                )
                .clicked();
            if (ask_clicked || submit_on_enter)
                && !state.advisor_loading
                && !state.advisor_prompt.trim().is_empty()
            {
                state.pending_action = Some(UiAction::RequestAdvisor(
                    state.advisor_prompt.trim().to_owned(),
                ));
                state.advisor_loading = true;
            }
            if state.advisor_loading {
                ui.label("Advisor is preparing a response...");
            }
            if let Some(advice) = &state.advisor_message {
                ui.separator();
                ui.label(RichText::new(advice).color(Color32::LIGHT_BLUE));
            }
        });
    state.advisor_open = is_open;
}

fn draw_placement_banner(context: &Context, state: &UiState) {
    if !state.data_center_placement_mode {
        return;
    }
    egui::Area::new("data_center_placement_banner".into())
        .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, 80.0))
        .interactable(false)
        .order(egui::Order::Foreground)
        .show(context, |ui| {
            pill(ui, |ui| {
                ui.label(
                    RichText::new(
                        "Left-click to build · Right-click the globe for site options · Esc to cancel",
                    )
                    .strong()
                    .color(Color32::from_rgb(110, 231, 183)),
                );
            });
        });
}

fn draw_data_center_cursor(context: &Context, state: &UiState) {
    if !state.data_center_placement_mode {
        return;
    }
    let Some(cursor) = context.input(|input| input.pointer.interact_pos()) else {
        return;
    };
    let Some((valid, message)) = state.placement_preview.as_ref() else {
        return;
    };
    let color = if *valid {
        Color32::from_rgb(52, 211, 153)
    } else if message.starts_with("Too close") {
        Color32::from_rgb(251, 191, 36)
    } else {
        Color32::from_rgb(248, 113, 113)
    };
    let painter = context.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("data_center_placement_cursor"),
    ));
    painter.circle_stroke(cursor, 12.0, Stroke::new(2.5_f32, color));
    painter.circle_filled(cursor, 2.5_f32, color);
    painter.text(
        cursor + Vec2::new(16.0, 16.0),
        egui::Align2::LEFT_TOP,
        message,
        egui::FontId::proportional(12.0),
        Color32::WHITE,
    );
}

fn draw_hub_quick_jump(context: &Context, state: &mut UiState, simulation: &Simulation) {
    egui::Area::new("hub_quick_jump".into())
        .anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -14.0))
        .show(context, |ui| {
            pill(ui, |ui| {
                ui.horizontal(|ui| {
                    for node in simulation
                        .nodes
                        .iter()
                        .filter(|node| node.owned && node.racks > 0)
                        .take(6)
                    {
                        let short_name: String = node
                            .id
                            .spec()
                            .name
                            .chars()
                            .take(3)
                            .collect::<String>()
                            .to_uppercase();
                        if ui
                            .small_button(short_name)
                            .on_hover_text(format!("Focus {}", node.id.spec().name))
                            .clicked()
                        {
                            state.pending_action = Some(UiAction::FocusNode(node.id));
                        }
                    }
                });
            });
        });
}

fn draw_navigation(context: &Context, state: &mut UiState, simulation: &Simulation) {
    egui::Area::new("navigation_sidebar".into())
        .fixed_pos(egui::pos2(12.0, 78.0))
        .show(context, |ui| {
            pill(ui, |ui| {
                ui.vertical(|ui| {
                    if icon_button(
                        ui,
                        if state.sidebar_collapsed {
                            UiIcon::ChevronRight
                        } else {
                            UiIcon::ChevronLeft
                        },
                        if state.sidebar_collapsed {
                            "Expand sidebar"
                        } else {
                            "Collapse sidebar"
                        },
                    )
                    .clicked()
                    {
                        state.sidebar_collapsed = !state.sidebar_collapsed;
                    }
                    for (tab, icon, title) in NavigationTab::ALL {
                        let selected = state.active_tab == Some(tab);
                        if nav_icon_button(ui, icon, title, selected, state.sidebar_collapsed)
                            .clicked()
                        {
                            state.selected_node = None;
                            state.active_tab = if selected { None } else { Some(tab) };
                        }
                    }
                });
            });
        });

    if let Some(tab) = state.active_tab {
        egui::Area::new("navigation_drawer".into())
            .fixed_pos(egui::pos2(
                if state.sidebar_collapsed { 76.0 } else { 158.0 },
                78.0,
            ))
            .show(context, |ui| {
                egui::Frame::group(ui.style())
                    .fill(Color32::from_rgba_unmultiplied(12, 15, 23, 224))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgb(51, 58, 76)))
                    .inner_margin(12.0)
                    .show(ui, |ui| {
                        ui.set_width(match tab {
                            NavigationTab::Models => 460.0,
                            NavigationTab::Market
                            | NavigationTab::Consortium
                            | NavigationTab::Auction
                            | NavigationTab::Leaders
                            | NavigationTab::Updates
                            | NavigationTab::Shop
                            | NavigationTab::Staff => 320.0,
                            NavigationTab::Analytics => 440.0,
                            NavigationTab::Badges => 340.0,
                            _ => 300.0,
                        });
                        ui.horizontal(|ui| {
                            ui.heading(tab.title());
                            if ui.small_button("×").clicked() {
                                state.active_tab = None;
                            }
                        });
                        ui.separator();
                        egui::ScrollArea::vertical()
                            .max_height((context.screen_rect().height() - 150.0).max(200.0))
                            .show(ui, |ui| match tab {
                                NavigationTab::Infrastructure => {
                                    ui.heading(format!(
                                        "Data Centers: {} / {}",
                                        simulation.player_data_center_count(),
                                        crate::sim::MAX_DATA_CENTERS_PER_CORP
                                    ));
                                    let build_button_label = if state.data_center_placement_mode {
                                        "CANCEL PLACEMENT".to_owned()
                                    } else {
                                        format!(
                                            "BUILD DATA CENTER · ${:.0}",
                                            crate::sim::DATA_CENTER_BUILD_COST
                                        )
                                    };
                                    let build_button = egui::Button::new(build_button_label).fill(
                                        if state.data_center_placement_mode {
                                            Color32::from_rgb(12, 105, 87)
                                        } else {
                                            Color32::from_rgb(66, 39, 103)
                                        },
                                    );
                                    if ui
                                        .add_enabled(
                                            state.data_center_placement_mode
                                                || simulation.player_data_center_count()
                                                    < crate::sim::MAX_DATA_CENTERS_PER_CORP,
                                            build_button,
                                        )
                                        .clicked()
                                    {
                                        state.pending_action =
                                            Some(UiAction::ToggleDataCenterPlacement);
                                    }
                                    if state.data_center_placement_mode {
                                        ui.colored_label(
                                            Color32::from_rgb(34, 211, 238),
                                            "Click any clear land site on the globe to build.",
                                        );
                                    }
                                    if ui.button("OPEN AI ADVISOR").clicked() {
                                        state.advisor_open = true;
                                    }
                                    ui.separator();
                                    ui.label(
                                        "Select a regional node on the map to manage its facility.",
                                    );
                                    ui.label("Mouse drag to pan · wheel to zoom");
                                    for region in RegionId::ALL {
                                        if ui
                                            .button(format!("FOCUS · {}", region.spec().name))
                                            .clicked()
                                        {
                                            state.pending_action =
                                                Some(UiAction::FocusNode(region));
                                        }
                                    }
                                    ui.label(format!(
                                        "Global cooling utilization: {:.0}%",
                                        simulation.cooling_load() * 100.0
                                    ));
                                    ui.label(format!(
                                        "Compute multiplier: {:.2}×",
                                        simulation.compute_multiplier_display()
                                    ));
                                }
                                NavigationTab::Models => draw_frontier_lab(ui, state, simulation),
                                NavigationTab::Tech => draw_tech(ui, state, simulation),
                                NavigationTab::Contracts => draw_contracts(ui, state, simulation),
                                NavigationTab::Staff => draw_staff(ui, state, simulation),
                                NavigationTab::Leaders => draw_leaders(ui, state, simulation),
                                NavigationTab::Market => draw_market(ui, state, simulation),
                                NavigationTab::Consortium => draw_consortium(ui, state, simulation),
                                NavigationTab::Auction => draw_auctions(ui, state, simulation),
                                NavigationTab::Updates => draw_market_news(ui, state, simulation),
                                NavigationTab::Analytics => {
                                    section7::draw_analytics_tab(ui, state, simulation)
                                }
                                NavigationTab::Badges => {
                                    section7::draw_achievements_tab(ui, simulation)
                                }
                                NavigationTab::Shop => draw_shop(ui, state, simulation),
                            });
                    });
            });
    }
}

fn draw_selected_node(context: &Context, state: &mut UiState, simulation: &Simulation) {
    let Some(id) = state.selected_node else {
        return;
    };
    if state.hardware_node != Some(id) {
        let node = simulation.node(id);
        state.hardware_node = Some(id);
        state.rack_specialization_draft = node.rack_specialization;
        state.single_rack_specialization_draft = node
            .rack_specializations
            .first()
            .copied()
            .unwrap_or(node.rack_specialization);
        state.overclock_draft = node.overclock;
        state.rack_index_draft = 0;
        state.cable_destination = RegionId::ALL
            .into_iter()
            .find(|candidate| *candidate != id && simulation.node(*candidate).owned)
            .or_else(|| RegionId::ALL.into_iter().find(|candidate| *candidate != id))
            .unwrap_or(RegionId::TokyoHq);
    }
    let spec = id.spec();
    let node = simulation.node(id);
    let screen = context.screen_rect();
    egui::Area::new("hub_drawer".into())
        .fixed_pos(egui::pos2((screen.width() - 390.0).max(224.0), 86.0))
        .show(context, |ui| {
            egui::Frame::group(ui.style())
                .fill(Color32::from_rgba_unmultiplied(11, 13, 20, 224))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(91, 78, 123)))
                .inner_margin(12.0)
                .show(ui, |ui| {
                    ui.set_width(340.0);
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.heading(spec.name);
                            ui.label(RichText::new(spec.country).color(Color32::GRAY));
                        });
                        if ui.button("×").clicked() {
                            state.selected_node = None;
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height((screen.height() - 125.0).max(240.0))
                        .show(ui, |ui| {
                            if !node.owned {
                                ui.label("REGIONAL HUB  /  OFFLINE");
                                ui.label(format!("Unlock cost  ${:.0}", spec.unlock_cost));
                                ui.label(format!(
                                    "Reputation required  {}",
                                    spec.reputation_required
                                ));
                                ui.label(format!("Ambient  {:.0} °C", spec.ambient_c));
                                ui.label(format!(
                                    "Electricity  ${:.2} / kWh",
                                    spec.electricity_rate
                                ));
                                ui.label(format!(
                                    "Free-cooling potential  {:+.0}%",
                                    (22.0 - spec.ambient_c) * 3.5
                                ));
                                if ui
                                    .add_enabled(
                                        simulation.credits >= spec.unlock_cost
                                            && simulation.reputation >= spec.reputation_required,
                                        egui::Button::new("UNLOCK REGIONAL HUB"),
                                    )
                                    .clicked()
                                {
                                    state.pending_action = Some(UiAction::UnlockNode(id));
                                }
                            } else {
                                draw_owned_hub_controls(ui, state, simulation, id);
                            }
                        });
                });
        });
}

fn draw_owned_hub_controls(
    ui: &mut egui::Ui,
    state: &mut UiState,
    simulation: &Simulation,
    id: RegionId,
) {
    let node = simulation.node(id);
    let stats = simulation.node_stats(id);
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!(
                "LV. {}  ·  {}",
                node.level,
                if stats.operational {
                    "ONLINE"
                } else {
                    "OFFLINE"
                }
            ))
            .strong()
            .color(if stats.operational {
                Color32::from_rgb(74, 222, 128)
            } else {
                Color32::from_rgb(239, 68, 68)
            }),
        );
        ui.label(format!("SLA {:.3}%", stats.uptime_sla_percent));
    });
    ui.label(format!(
        "{} × {} GPU racks  ·  {:.1} TFLOPS",
        node.racks,
        rack_tier_name(node.rack_tier),
        stats.compute_tflops
    ));
    ui.label(format!(
        "Power {:.1}/{:.0} kW ({:.0}%)  ·  Grid {:.1} kW  ·  Green {:.1} kW",
        stats.power_kw,
        stats.power_capacity_kw,
        stats.power_load_percent,
        stats.grid_import_kw,
        stats.renewable_kw
    ));
    ui.label(format!(
        "Temp {:.1} °C  ·  Cooling {:.0} kW  ·  Wear {:.1}%",
        stats.temperature_c, stats.cooling_capacity_kw, stats.wear_percent
    ));
    ui.label(format!(
        "Net ${:+.2}/s  ·  {:.0} TPS  ·  {:.0} ms route",
        stats.net_income_per_second, stats.tokens_per_second, stats.latency_ms
    ));
    if stats.power_tripped {
        ui.colored_label(Color32::from_rgb(239, 68, 68), "PSU BREAKER TRIPPED");
    } else if node.grid_outage_remaining_seconds > 0.0 {
        ui.colored_label(
            Color32::from_rgb(245, 158, 11),
            if node.ups_remaining_seconds > 0.0 {
                "GRID OUTAGE · UPS ACTIVE"
            } else {
                "GRID OUTAGE · POWER LOST"
            },
        );
    }

    ui.collapsing("Compute & rack engineering", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} · tier {} / 10",
                rack_tier_name(node.rack_tier),
                node.rack_tier
            ));
            let cost = simulation.hardware_cost(id, HardwarePurchase::RackGeneration);
            if ui
                .add_enabled(
                    node.rack_tiers.iter().any(|tier| *tier < 10) && simulation.credits >= cost,
                    egui::Button::new(format!("UPGRADE ALL RACKS  ·  ${cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::UpgradeAllRacks(id));
            }
        });
        let foundry_cost = simulation.hardware_cost(id, HardwarePurchase::AsicFoundry);
        if ui
            .add_enabled(
                node.asic_fabrication_tier < 5
                    && node.racks > 0
                    && simulation.credits >= foundry_cost,
                egui::Button::new(format!(
                    "ASIC / TPU FOUNDRY TIER {}  ·  ${foundry_cost:.0}",
                    node.asic_fabrication_tier
                )),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::UpgradeAsicFoundry(id));
        }
        if node.asic_fabrication_tier > 0 {
            ui.small(format!(
                "In-house accelerators: +{}% compute · -{}% rack cost",
                node.asic_fabrication_tier * 12,
                node.asic_fabrication_tier * 8
            ));
        }
        if !node.rack_tiers.is_empty() {
            state.rack_index_draft = state.rack_index_draft.min(node.rack_tiers.len() - 1);
            ui.horizontal(|ui| {
                let previous_index = state.rack_index_draft;
                egui::ComboBox::from_id_salt(("individual_rack", id))
                    .selected_text(format!(
                        "Rack {} · Tier {}",
                        state.rack_index_draft + 1,
                        node.rack_tiers[state.rack_index_draft]
                    ))
                    .show_ui(ui, |ui| {
                        for (index, tier) in node.rack_tiers.iter().enumerate() {
                            ui.selectable_value(
                                &mut state.rack_index_draft,
                                index,
                                format!("Rack {} · Tier {}", index + 1, tier),
                            );
                        }
                    });
                if state.rack_index_draft != previous_index {
                    state.single_rack_specialization_draft = node
                        .rack_specializations
                        .get(state.rack_index_draft)
                        .copied()
                        .unwrap_or(node.rack_specialization);
                }
                let tier = node.rack_tiers[state.rack_index_draft];
                let cost = simulation
                    .hardware_cost(id, HardwarePurchase::IndividualRack(state.rack_index_draft));
                if ui
                    .add_enabled(
                        tier < 10 && simulation.credits >= cost,
                        egui::Button::new(format!("UPGRADE RACK  ·  ${cost:.0}")),
                    )
                    .clicked()
                {
                    state.pending_action = Some(UiAction::UpgradeRack(id, state.rack_index_draft));
                }
            });
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("rack_specialization", id))
                    .selected_text(state.single_rack_specialization_draft.name())
                    .show_ui(ui, |ui| {
                        for specialization in RackSpecialization::ALL {
                            ui.selectable_value(
                                &mut state.single_rack_specialization_draft,
                                specialization,
                                specialization.name(),
                            );
                        }
                    });
                let cost = simulation.hardware_cost(
                    id,
                    HardwarePurchase::IndividualSpecialization(state.rack_index_draft),
                );
                let current = node
                    .rack_specializations
                    .get(state.rack_index_draft)
                    .copied()
                    .unwrap_or(node.rack_specialization);
                if ui
                    .add_enabled(
                        state.single_rack_specialization_draft != current
                            && simulation.credits >= cost,
                        egui::Button::new(format!("SET RACK TYPE  ·  ${cost:.0}")),
                    )
                    .clicked()
                {
                    state.pending_action = Some(UiAction::SetIndividualRackSpecialization(
                        id,
                        state.rack_index_draft,
                        state.single_rack_specialization_draft,
                    ));
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label("Bulk:");
            egui::ComboBox::from_id_salt(("rack_specialization_bulk", id))
                .selected_text(state.rack_specialization_draft.name())
                .show_ui(ui, |ui| {
                    for specialization in RackSpecialization::ALL {
                        ui.selectable_value(
                            &mut state.rack_specialization_draft,
                            specialization,
                            specialization.name(),
                        );
                    }
                });
            let cost = simulation.hardware_cost(id, HardwarePurchase::Specialization);
            if ui
                .add_enabled(
                    node.racks > 0
                        && state.rack_specialization_draft != node.rack_specialization
                        && simulation.credits >= cost,
                    egui::Button::new(format!("APPLY  ·  ${cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::SetRackSpecialization(
                    id,
                    state.rack_specialization_draft,
                ));
            }
        });
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("overclock_profile", id))
                .selected_text(state.overclock_draft.name())
                .show_ui(ui, |ui| {
                    for profile in OverclockProfile::ALL {
                        if profile == OverclockProfile::Cryogenic {
                            ui.add_enabled_ui(
                                simulation.tech_is_unlocked(TechKind::CryogenicCooling),
                                |ui| {
                                    ui.selectable_value(
                                        &mut state.overclock_draft,
                                        profile,
                                        profile.name(),
                                    );
                                },
                            );
                        } else {
                            ui.selectable_value(
                                &mut state.overclock_draft,
                                profile,
                                profile.name(),
                            );
                        }
                    }
                });
            if ui
                .add_enabled(
                    state.overclock_draft != node.overclock,
                    egui::Button::new("APPLY CLOCK PROFILE"),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::SetOverclock(id, state.overclock_draft));
            }
        });
        ui.label(format!(
            "Floor Phase {} · {} rack slots",
            node.floor_phase,
            floor_slots(node.floor_phase)
        ));
        let floor_cost = simulation.hardware_cost(id, HardwarePurchase::CampusExpansion);
        if ui
            .add_enabled(
                node.floor_phase < 4 && simulation.credits >= floor_cost,
                egui::Button::new(format!("EXPAND CAMPUS FLOOR  ·  ${floor_cost:.0}")),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::ExpandFloor(id));
        }
        ui.horizontal_wrapped(|ui| {
            purchase_button(
                state,
                ui,
                simulation,
                id,
                BuildingKind::GpuRack,
                "ADD GPU RACK",
            );
            if node.racks > 1 && ui.button("SALVAGE RACK").clicked() {
                state.pending_action = Some(UiAction::Decommission(id, BuildingKind::GpuRack));
            }
        });
    });

    ui.collapsing("Power & resilience", |ui| {
        ui.label(format!(
            "PSU Tier {} · {} backup bank(s)",
            node.psu_tier, node.backup_banks
        ));
        let psu_cost = simulation.hardware_cost(id, HardwarePurchase::Psu);
        if ui
            .add_enabled(
                node.psu_tier < 10 && simulation.credits >= psu_cost,
                egui::Button::new(format!("UPGRADE PSU  ·  ${psu_cost:.0}")),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::UpgradePsu(id));
        }
        let backup_cost = simulation.hardware_cost(id, HardwarePurchase::BackupBank);
        if ui
            .add_enabled(
                node.backup_banks < 10 && simulation.credits >= backup_cost,
                egui::Button::new(format!("ADD DIESEL / BATTERY UPS  ·  ${backup_cost:.0}")),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::AddBackupBank(id));
        }
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("renewable_kind", id))
                .selected_text(state.renewable_draft.name())
                .show_ui(ui, |ui| {
                    for kind in RenewableKind::ALL {
                        ui.selectable_value(&mut state.renewable_draft, kind, kind.name());
                    }
                });
            let purchase = HardwarePurchase::Renewable(state.renewable_draft);
            let cost = simulation.hardware_cost(id, purchase);
            if ui
                .add_enabled(
                    simulation.credits >= cost,
                    egui::Button::new(format!("BUILD  ·  ${cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::BuildRenewable(id, state.renewable_draft));
            }
        });
        ui.label(format!(
            "Renewables: {} solar · {} wind · {} SMR",
            node.solar_arrays, node.wind_turbines, node.smr_units
        ));
        ui.label(format!(
            "Maintenance crews: {} · automatic wear repair",
            simulation.staff_count(StaffKind::MaintenanceCrew)
        ));
    });

    ui.collapsing("Thermal & cooling", |ui| {
        ui.horizontal(|ui| {
            ui.label(node.cooling_tier.name());
            let cooling_cost = simulation.hardware_cost(id, HardwarePurchase::Cooling);
            let can_upgrade = node.cooling_units > 0
                && node.cooling_tier != CoolingTier::Immersion
                && simulation.credits >= cooling_cost
                && (node.cooling_tier != CoolingTier::DirectToChip
                    || simulation.tech_is_unlocked(TechKind::LiquidImmersionCooling));
            if ui
                .add_enabled(
                    can_upgrade,
                    egui::Button::new(format!("UPGRADE  ·  ${cooling_cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::UpgradeCooling(id));
            }
        });
        ui.horizontal_wrapped(|ui| {
            purchase_button(
                state,
                ui,
                simulation,
                id,
                BuildingKind::CoolingUnit,
                "ADD COOLING",
            );
            if node.cooling_units > 0 && ui.button("SALVAGE COOLING").clicked() {
                state.pending_action = Some(UiAction::Decommission(id, BuildingKind::CoolingUnit));
            }
            if ui.button("AUTO-BALANCE").clicked() {
                state.pending_action = Some(UiAction::AutoBalanceCooling(id));
            }
        });
    });

    ui.collapsing("Network, routing & security", |ui| {
        ui.label(format!(
            "Uplinks {} · Fiber {:.0} Gbps · NVLink / IB Tier {} · Firewall {}/5",
            node.uplinks, stats.fiber_capacity_gbps, node.interconnect_tier, node.security_tier
        ));
        ui.horizontal_wrapped(|ui| {
            let fiber_cost = simulation.hardware_cost(id, HardwarePurchase::Fiber);
            if ui
                .add_enabled(
                    node.fiber_tier < 10 && simulation.credits >= fiber_cost,
                    egui::Button::new(format!("UPGRADE FIBER  ·  ${fiber_cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::UpgradeFiber(id));
            }
            let interconnect_cost = simulation.hardware_cost(id, HardwarePurchase::Interconnect);
            if ui
                .add_enabled(
                    node.interconnect_tier < 5 && simulation.credits >= interconnect_cost,
                    egui::Button::new(format!("UPGRADE FABRIC  ·  ${interconnect_cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::UpgradeInterconnect(id));
            }
        });
        ui.horizontal_wrapped(|ui| {
            purchase_button(
                state,
                ui,
                simulation,
                id,
                BuildingKind::Uplink,
                "ADD UPLINK",
            );
            if node.uplinks > 0 && ui.button("SALVAGE UPLINK").clicked() {
                state.pending_action = Some(UiAction::Decommission(id, BuildingKind::Uplink));
            }
            let firewall_cost = simulation.hardware_cost(id, HardwarePurchase::Firewall);
            if ui
                .add_enabled(
                    node.security_tier < 5 && simulation.credits >= firewall_cost,
                    egui::Button::new(format!("FIREWALL  ·  ${firewall_cost:.0}")),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::UpgradeSecurity(id));
            }
        });
        let owned_destinations = RegionId::ALL
            .into_iter()
            .filter(|destination| *destination != id && simulation.node(*destination).owned)
            .collect::<Vec<_>>();
        if !owned_destinations.is_empty() {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("cable_destination", id))
                    .selected_text(state.cable_destination.spec().name)
                    .show_ui(ui, |ui| {
                        for destination in owned_destinations {
                            ui.selectable_value(
                                &mut state.cable_destination,
                                destination,
                                destination.spec().name,
                            );
                        }
                    });
                let cost = simulation
                    .hardware_cost(id, HardwarePurchase::SubseaCable(state.cable_destination));
                let exists = simulation.subsea_cables.iter().any(|cable| {
                    (cable.source == id && cable.destination == state.cable_destination)
                        || (cable.destination == id && cable.source == state.cable_destination)
                });
                if ui
                    .add_enabled(
                        !exists && simulation.credits >= cost,
                        egui::Button::new(format!("BUILD PRIVATE CABLE  ·  ${cost:.0}")),
                    )
                    .clicked()
                {
                    state.pending_action =
                        Some(UiAction::BuildSubseaCable(id, state.cable_destination));
                }
            });
        } else {
            ui.small("Unlock another region to connect a private subsea cable.");
        }
        match simulation.route_inference_request(id) {
            Some(route) => ui.label(format!("Inference routed to {}", route.spec().name)),
            None => ui.colored_label(
                Color32::from_rgb(245, 158, 11),
                "No healthy inference route",
            ),
        }
    });

    ui.collapsing("SLA & regional deals", |ui| {
        ui.label(format!(
            "Redundancy Tier {} · SLA up to {:.3}%",
            node.redundancy_tier, stats.uptime_sla_percent
        ));
        let redundancy_cost = simulation.hardware_cost(id, HardwarePurchase::Redundancy);
        if ui
            .add_enabled(
                node.redundancy_tier < 4 && simulation.credits >= redundancy_cost,
                egui::Button::new(format!("UPGRADE REDUNDANCY  ·  ${redundancy_cost:.0}")),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::UpgradeRedundancy(id));
        }
        let incentive_cost = simulation.hardware_cost(id, HardwarePurchase::RegionalIncentive);
        if ui
            .add_enabled(
                node.incentive_remaining_seconds <= 0.0 && simulation.credits >= incentive_cost,
                egui::Button::new(format!(
                    "REGIONAL BUILD / GREEN DEAL  ·  ${incentive_cost:.0}"
                )),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::ActivateRegionalIncentive(id));
        }
        if node.incentive_remaining_seconds > 0.0 {
            ui.label(format!(
                "Incentive active for {:.0}s · -30% energy and build costs",
                node.incentive_remaining_seconds
            ));
        }
        section8::draw_hub_automation_controls(ui, state, simulation, id);
    });
}

fn rack_tier_name(tier: u8) -> &'static str {
    match tier.clamp(1, 10) {
        1..=2 => "Commodity Blade",
        3..=4 => "H100-Class",
        5..=6 => "Blackwell-Class",
        7..=8 => "Optical Tensor",
        _ => "Quantum Hybrid",
    }
}

fn floor_slots(phase: u8) -> u32 {
    match phase.clamp(1, 4) {
        1 => 3,
        2 => 8,
        3 => 18,
        _ => 36,
    }
}

fn draw_frontier_lab(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.label(
        RichText::new("FRONTIER LAB  ·  MODEL REGISTRY")
            .strong()
            .color(Color32::from_rgb(189, 148, 255)),
    );
    ui.label(format!(
        "Permanent TPS: +{:.0}%  ·  Community talent: +{:.0}%",
        simulation.model_lab.permanent_tps_bonus * 100.0,
        simulation.model_lab.community_talent * 100.0
    ));
    ui.separator();
    ui.horizontal(|ui| {
        ui.heading("Model specification");
        if let Some(badge) = state.model_draft.capability_badge() {
            ui.label(
                RichText::new(badge)
                    .strong()
                    .color(Color32::from_rgb(225, 29, 72)),
            );
        }
    });
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut state.model_draft.name)
                .hint_text("Model name")
                .desired_width(255.0),
        );
        ui.add(
            egui::TextEdit::singleline(&mut state.model_draft.version)
                .hint_text("v1.0")
                .desired_width(100.0),
        );
    });
    ui.label("CAPABILITIES · select more than one to unlock cross-modal synergies");
    egui::Grid::new("model_capability_chips")
        .num_columns(4)
        .spacing(Vec2::new(6.0, 4.0))
        .show(ui, |ui| {
            for (index, capability) in ModelCapability::ALL.into_iter().enumerate() {
                let selected = state.model_draft.capabilities.contains(&capability);
                let fill = if selected {
                    Color32::from_rgb(76, 29, 149)
                } else {
                    Color32::from_rgb(18, 22, 32)
                };
                let color = if selected {
                    Color32::WHITE
                } else {
                    Color32::from_rgb(180, 190, 205)
                };
                if ui
                    .add_sized(
                        Vec2::new(88.0, 25.0),
                        egui::Button::new(RichText::new(capability.name()).color(color))
                            .fill(fill)
                            .stroke(Stroke::new(
                                1.0_f32,
                                if selected {
                                    Color32::from_rgb(225, 29, 72)
                                } else {
                                    Color32::from_rgb(55, 65, 81)
                                },
                            ))
                            .corner_radius(4.0),
                    )
                    .clicked()
                {
                    toggle_model_capability(&mut state.model_draft.capabilities, capability);
                }
                if index % 4 == 3 {
                    ui.end_row();
                }
            }
        });
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("model_architecture")
            .selected_text(state.model_draft.architecture.name())
            .show_ui(ui, |ui| {
                let sparse_activation = simulation.tech_is_unlocked(TechKind::SparseActivation);
                for architecture in ModelArchitecture::ALL {
                    if architecture == ModelArchitecture::MixtureOfExperts {
                        ui.add_enabled_ui(sparse_activation, |ui| {
                            ui.selectable_value(
                                &mut state.model_draft.architecture,
                                architecture,
                                architecture.name(),
                            );
                        });
                    } else {
                        ui.selectable_value(
                            &mut state.model_draft.architecture,
                            architecture,
                            architecture.name(),
                        );
                    }
                }
            });
    });
    let max_parameters_b = if simulation.tech_is_unlocked(TechKind::QuantumErrorCorrection) {
        1_000_000.0
    } else {
        100_000.0
    };
    state.model_draft.parameters_b = state.model_draft.parameters_b.min(max_parameters_b);
    ui.add(
        egui::Slider::new(&mut state.model_draft.parameters_b, 1.0..=max_parameters_b)
            .logarithmic(true)
            .custom_formatter(|value, _| format_model_size(value))
            .text("Parameters"),
    );
    ui.small(format!(
        "Estimated VRAM: {:.0} GB{}",
        simulation.model_vram_usage_gb(state.model_draft.parameters_b),
        if simulation.tech_is_unlocked(TechKind::FlashAttention) {
            " · Flash Attention optimized"
        } else {
            ""
        }
    ));
    ui.add(
        egui::Slider::new(&mut state.model_draft.allocation, 0.01..=1.0)
            .custom_formatter(|value, _| format!("{:.0}%", value * 100.0))
            .text("Idle compute allocation"),
    );
    let can_self_play = simulation.model_lab.trained_count() > 0;
    ui.horizontal(|ui| {
        ui.label("Dataset");
        egui::ComboBox::from_id_salt("model_dataset")
            .selected_text(state.model_draft.dataset.name())
            .show_ui(ui, |ui| {
                for dataset in DatasetQuality::ALL {
                    if dataset == DatasetQuality::SyntheticSelfPlay {
                        ui.add_enabled_ui(can_self_play, |ui| {
                            ui.selectable_value(
                                &mut state.model_draft.dataset,
                                dataset,
                                dataset.name(),
                            );
                        });
                    } else {
                        ui.selectable_value(
                            &mut state.model_draft.dataset,
                            dataset,
                            dataset.name(),
                        );
                    }
                }
            });
    });
    if state.model_draft.dataset == DatasetQuality::SyntheticSelfPlay {
        ui.small("Trained models feed cleaner synthetic data into the next training run.");
    }
    let estimated_cost = state.model_draft.estimated_training_cost();
    let synergy_summary = state.model_draft.synergy_summary();
    ui.label(format!(
        "{} capabilities · POWER SCORE {} · {} · ${estimated_cost:.0} · {:.0}s",
        state.model_draft.capabilities.len(),
        state.model_draft.power_score(),
        if synergy_summary.is_empty() {
            "No active synergy"
        } else {
            &synergy_summary
        },
        state.model_draft.estimated_training_duration()
    ));
    if ui
        .add_enabled(
            simulation.credits >= estimated_cost
                && !state.model_draft.name.trim().is_empty()
                && (simulation.model_lab.queue.len() < 5
                    || simulation.model_lab.active_model_id.is_none()),
            egui::Button::new("CREATE / QUEUE MODEL"),
        )
        .clicked()
    {
        state.pending_action = Some(UiAction::CreateModel(state.model_draft.clone()));
    }

    ui.separator();
    ui.horizontal(|ui| {
        ui.heading("Training run");
        if let Some(active) = simulation.model_lab.active() {
            ui.label(
                RichText::new(active.status.name())
                    .strong()
                    .color(model_status_color(active.status)),
            );
        }
    });
    if let Some(active) = simulation.model_lab.active() {
        ui.label(format!(
            "{} {}  ·  {:.1}% allocated  ·  {:.0}/{:.0} effective seconds",
            active.draft.name,
            active.draft.version,
            active.draft.allocation * 100.0,
            active.progress_seconds,
            active.required_seconds
        ));
        ui.add(egui::ProgressBar::new(
            (active.progress_seconds / active.required_seconds).clamp(0.0, 1.0),
        ));
        ui.horizontal(|ui| {
            ui.label(format!(
                "Auto-checkpoints: {}  ·  last at {:.0}s",
                active.checkpoint_count, active.checkpoint_progress
            ));
            if active.status == ModelStatus::Diverged {
                if ui.button("ROLL BACK TO CHECKPOINT").clicked() {
                    state.pending_action = Some(UiAction::RollbackModel(active.id));
                }
                if ui.button("HALVE LEARNING RATE").clicked() {
                    state.pending_action = Some(UiAction::TuneModel(active.id));
                }
            } else {
                ui.label(format!("LR {:.5}", active.learning_rate));
            }
        });
        draw_loss_curve(ui, &active.loss_curve);
    } else {
        ui.label("No active run. Create a model to put idle GPU capacity to work.");
    }
    let queued = simulation.model_lab.queued_models().collect::<Vec<_>>();
    if !queued.is_empty() {
        ui.collapsing(format!("Training queue ({}/5)", queued.len()), |ui| {
            for (index, model) in queued.iter().enumerate() {
                ui.label(format!(
                    "{}. {} {}  ·  {}",
                    index + 1,
                    model.draft.name,
                    model.draft.version,
                    format_model_size(model.draft.parameters_b)
                ));
            }
        });
    }

    ui.separator();
    ui.heading(format!(
        "Registry  ·  {} model(s)",
        simulation.model_lab.models.len()
    ));
    for model in &simulation.model_lab.models {
        let selected = state.selected_model_id == Some(model.id);
        let row = format!(
            "#{}  {} {}  ·  {}  ·  POWER {}  ·  {}",
            model.id,
            model.draft.name,
            model.draft.version,
            model.draft.capability_summary(),
            model.power_score(),
            model.status.name()
        );
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(selected, row).clicked() {
                state.selected_model_id = Some(model.id);
                state.selected_model_price = model.price_per_million;
                state.selected_quantization = model.quantization;
            }
            if let Some(badge) = model.draft.capability_badge() {
                ui.label(
                    RichText::new(badge)
                        .strong()
                        .color(Color32::from_rgb(225, 29, 72)),
                );
            }
        });
    }
    if state.selected_model_id.is_none() {
        state.selected_model_id = simulation.model_lab.models.first().map(|model| model.id);
        if let Some(model) = simulation
            .model_lab
            .models
            .iter()
            .find(|model| Some(model.id) == state.selected_model_id)
        {
            state.selected_model_price = model.price_per_million;
            state.selected_quantization = model.quantization;
        }
    }
    if let Some(model) = state
        .selected_model_id
        .and_then(|id| simulation.model_lab.model(id))
    {
        draw_selected_model(ui, state, simulation, model);
    }

    ui.collapsing("Legacy model programs", |ui| {
        ui.label("For compatibility with existing empires; trains the original yield bonuses.");
        ui.add(
            egui::Slider::new(&mut state.training_allocation, 0.05..=0.75)
                .text("Compute allocation"),
        );
        let legacy_active = simulation.active_training().is_some();
        for model in ModelKind::ALL {
            let trained = simulation.trained_models.contains(&model);
            if ui
                .add_enabled(
                    !trained && !legacy_active && simulation.model_lab.active_model_id.is_none(),
                    egui::Button::new(if trained {
                        format!("{}  ·  TRAINED", model.name())
                    } else {
                        format!("TRAIN {}", model.name())
                    }),
                )
                .clicked()
            {
                state.pending_action =
                    Some(UiAction::StartTraining(model, state.training_allocation));
            }
        }
    });
}

fn draw_selected_model(
    ui: &mut egui::Ui,
    state: &mut UiState,
    simulation: &Simulation,
    model: &ModelRecord,
) {
    ui.separator();
    ui.heading(format!("{}  {}", model.draft.name, model.draft.version));
    ui.label(format!(
        "{} · POWER {} · {} · {} · {}",
        model.draft.capability_summary(),
        model.power_score(),
        model.draft.architecture.name(),
        format_model_size(model.draft.parameters_b),
        model.draft.dataset.name()
    ));
    ui.horizontal_wrapped(|ui| {
        if let Some(badge) = model.draft.capability_badge() {
            ui.colored_label(Color32::from_rgb(225, 29, 72), badge);
        }
        let synergies = model.draft.synergy_summary();
        if !synergies.is_empty() {
            ui.colored_label(Color32::from_rgb(189, 148, 255), synergies);
        }
    });
    if let Some(parent_id) = model.draft.parent_id {
        let parent = simulation
            .model_lab
            .model(parent_id)
            .map(|parent| format!("{} {}", parent.draft.name, parent.draft.version))
            .unwrap_or_else(|| format!("model #{parent_id}"));
        ui.label(format!("Lineage: {parent} → this model"));
    } else {
        ui.label("Lineage: foundation model");
    }
    ui.horizontal(|ui| {
        ui.label(format!("ELO {}", model.elo));
        ui.label(format!(
            "Hallucination {:.1}%  ·  Retention {:.0}%",
            model.hallucination_rate * 100.0,
            model.customer_retention * 100.0
        ));
        ui.label(format!(
            "Context {}",
            format_context(model.context_window_tokens)
        ));
    });
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                model.status == ModelStatus::Ready && !model.archived,
                egui::Button::new(if model.hosted {
                    "STOP HOSTING"
                } else {
                    "HOST API"
                }),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::SetModelHosting(model.id, !model.hosted));
        }
        if ui
            .add_enabled(
                model.status == ModelStatus::Ready && !model.archived,
                egui::Button::new(if model.open_source {
                    "CLOSE SOURCE"
                } else {
                    "OPEN SOURCE  +100 REP"
                }),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::SetModelOpenSource(model.id, !model.open_source));
        }
        if model.hosted && !model.safety_checked {
            ui.colored_label(
                Color32::from_rgb(245, 158, 11),
                "Safety skipped: PR/fine risk",
            );
        }
    });
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                model.status == ModelStatus::Ready && !model.safety_checked,
                egui::Button::new("RUN SAFETY / ALIGNMENT EVAL"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::EvaluateModelSafety(model.id));
        }
        if ui
            .add_enabled(
                model.status == ModelStatus::Ready && model.context_window_tokens < 10_000_000,
                egui::Button::new("UPGRADE CONTEXT"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::UpgradeModelContext(model.id));
        }
        if ui
            .add_enabled(
                model.status == ModelStatus::Ready && !model.archived,
                egui::Button::new("RLHF  ·  $2,500"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::RunModelRlhf(model.id));
        }
    });
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(("model_quantization", model.id))
            .selected_text(state.selected_quantization.name())
            .show_ui(ui, |ui| {
                for quantization in ModelQuantization::ALL {
                    if ui
                        .selectable_value(
                            &mut state.selected_quantization,
                            quantization,
                            quantization.name(),
                        )
                        .clicked()
                    {
                        state.pending_action =
                            Some(UiAction::SetModelQuantization(model.id, quantization));
                    }
                }
            });
        if model.status == ModelStatus::Ready && !model.archived {
            let response = ui.add(
                egui::Slider::new(&mut state.selected_model_price, 0.1..=500.0)
                    .logarithmic(true)
                    .text("$ / 1M tokens"),
            );
            if response.changed() {
                state.pending_action = Some(UiAction::SetModelPrice(
                    model.id,
                    state.selected_model_price,
                ));
            }
        }
    });
    ui.small(format!(
        "Benchmarks  ·  Code {}  Math {}  Reasoning {}  Creative {}  Speed {}",
        model.benchmarks.coding,
        model.benchmarks.math,
        model.benchmarks.reasoning,
        model.benchmarks.creative,
        model.benchmarks.speed
    ));
    if let Some(specialization) = model.draft.specialization {
        ui.label(format!("Fine-tuned for {}", specialization.name()));
    }
    if model.status == ModelStatus::Ready && !model.archived {
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt(("fine_tune_specialization", model.id))
                .selected_text(state.fine_tune_specialization.name())
                .show_ui(ui, |ui| {
                    for specialization in FineTuneSpecialization::ALL {
                        ui.selectable_value(
                            &mut state.fine_tune_specialization,
                            specialization,
                            specialization.name(),
                        );
                    }
                });
            if ui.button("FINE-TUNE CHILD").clicked() {
                state.pending_action = Some(UiAction::FineTuneModel(
                    model.id,
                    state.fine_tune_specialization,
                ));
            }
            if ui.button("DISTILL EDGE CHILD").clicked() {
                state.pending_action = Some(UiAction::DistillModel(model.id));
            }
            if ui.button("ARCHIVE / SUNSET").clicked() {
                state.pending_action = Some(UiAction::ArchiveModel(model.id));
            }
        });
    }
    if model.hosted {
        ui.label(format!(
            "Live API revenue: ${:.3}/s",
            simulation
                .model_lab
                .api_revenue_per_second(simulation.tokens_per_second())
        ));
    }
}

fn draw_loss_curve(ui: &mut egui::Ui, loss: &[f32]) {
    ui.horizontal(|ui| {
        ui.strong("LIVE TRAINING LOSS");
        ui.label(loss.last().map_or_else(
            || "waiting for samples".to_owned(),
            |value| format!("{value:.3}"),
        ));
    });
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 72.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, Color32::from_rgb(7, 10, 17));
    if loss.len() < 2 {
        return;
    }
    let low = loss.iter().copied().fold(f32::INFINITY, f32::min);
    let high = loss.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let range = (high - low).max(0.001);
    let points = loss
        .iter()
        .enumerate()
        .map(|(index, value)| {
            egui::pos2(
                egui::lerp(
                    rect.left()..=rect.right(),
                    index as f32 / (loss.len() - 1) as f32,
                ),
                egui::lerp(rect.bottom()..=rect.top(), (value - low) / range),
            )
        })
        .collect::<Vec<_>>();
    painter.add(egui::Shape::line(
        points,
        Stroke::new(1.5_f32, Color32::from_rgb(34, 211, 238)),
    ));
}

fn format_model_size(parameters_b: f64) -> String {
    if parameters_b >= 1_000.0 {
        format!("{:.1}T", parameters_b / 1_000.0)
    } else {
        format!("{parameters_b:.0}B")
    }
}

fn toggle_model_capability(capabilities: &mut Vec<ModelCapability>, capability: ModelCapability) {
    if let Some(index) = capabilities
        .iter()
        .position(|selected| *selected == capability)
    {
        if capabilities.len() > 1 {
            capabilities.remove(index);
        }
    } else {
        capabilities.push(capability);
    }
}

fn format_context(tokens: u32) -> String {
    match tokens {
        0..=4_096 => "4K".to_owned(),
        4_097..=131_072 => "128K".to_owned(),
        _ => "10M".to_owned(),
    }
}

fn model_status_color(status: ModelStatus) -> Color32 {
    match status {
        ModelStatus::Queued => Color32::from_rgb(148, 163, 184),
        ModelStatus::Training => Color32::from_rgb(34, 211, 238),
        ModelStatus::Diverged => Color32::from_rgb(239, 68, 68),
        ModelStatus::Ready => Color32::from_rgb(74, 222, 128),
        ModelStatus::Archived => Color32::from_rgb(107, 114, 128),
    }
}

fn draw_tech(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.label(
        RichText::new(format!(
            "{:.1} RP  ·  +{:.2} RP/s  ·  {} / 3 queued",
            simulation.research.points,
            simulation.research.points_per_second,
            simulation.research.queue.len()
        ))
        .strong()
        .color(Color32::from_rgb(34, 211, 238)),
    );
    if let (Some(tech), Some(cost)) = (
        simulation.research.queue.first(),
        simulation.current_research_cost(),
    ) {
        let fraction = (simulation.research.progress_points / cost).clamp(0.0, 1.0) as f32;
        ui.add(egui::ProgressBar::new(fraction).text(format!(
            "{} · {:.0}/{cost:.0} RP",
            tech.name(),
            simulation.research.progress_points
        )));
    }
    for (index, tech) in simulation.research.queue.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.small(format!(
                "{}{}  ·  {} RP",
                if index == 0 {
                    "RESEARCHING "
                } else {
                    "QUEUED "
                },
                tech.name(),
                tech.research_cost()
            ));
            if ui.small_button("×").clicked() {
                state.pending_action = Some(UiAction::CancelResearch(index));
            }
        });
    }
    let mut funding = simulation.research.funding;
    if ui
        .add(
            egui::Slider::new(&mut funding, 0.0..=1.0)
                .text("R&D funding")
                .custom_formatter(|value, _| {
                    format!("{:.0}% · {:.1}× RP", value * 100.0, 1.0 + value)
                }),
        )
        .changed()
    {
        state.pending_action = Some(UiAction::SetResearchFunding(funding));
    }
    ui.small("Funding adds up to 2× research speed; it costs up to $0.50/s.");
    ui.separator();

    for branch in TechBranch::ALL {
        ui.collapsing(branch.name(), |ui| {
            for tech in TechKind::ALL
                .into_iter()
                .filter(|tech| tech.branch() == branch)
            {
                let status = simulation.research_status(tech);
                let level = simulation.research_level(tech);
                let status_text = match status {
                    ResearchNodeStatus::Locked => "LOCKED",
                    ResearchNodeStatus::Available => "AVAILABLE",
                    ResearchNodeStatus::Queued => "QUEUED",
                    ResearchNodeStatus::Researching => "RESEARCHING",
                    ResearchNodeStatus::Completed => "COMPLETED",
                };
                let title = if tech.repeatable() {
                    if tech.maximum_level() == u32::MAX {
                        format!("{} · Lv. {level}", tech.name())
                    } else {
                        format!("{} · Lv. {level}/{}", tech.name(), tech.maximum_level())
                    }
                } else {
                    tech.name().to_owned()
                };
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).strong());
                        ui.small(status_text);
                    });
                    ui.small(tech.benefit());
                    if !tech.prerequisites().is_empty() {
                        let prerequisites = tech
                            .prerequisites()
                            .iter()
                            .map(|prerequisite| prerequisite.name())
                            .collect::<Vec<_>>()
                            .join(" + ");
                        ui.small(format!("Requires: {prerequisites}"));
                    }
                    if tech.reputation_required() > simulation.reputation {
                        ui.small(format!(
                            "Requires {} reputation",
                            tech.reputation_required()
                        ));
                    }
                    if status == ResearchNodeStatus::Available
                        && simulation.research.queue.len() < 3
                        && ui
                            .button(format!(
                                "QUEUE · {:.0} RP",
                                simulation.tech_research_cost(tech)
                            ))
                            .clicked()
                    {
                        state.pending_action = Some(UiAction::QueueResearch(tech));
                    }
                });
            }
        });
    }
}

fn draw_pinned_contract(context: &Context, simulation: &Simulation) {
    let Some(contract) = simulation
        .active_contract
        .as_ref()
        .filter(|_| simulation.contract_management.pinned_hud)
    else {
        return;
    };
    egui::Area::new("pinned_contract_hud".into())
        .anchor(egui::Align2::RIGHT_TOP, Vec2::new(-18.0, 104.0))
        .interactable(false)
        .show(context, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(9, 12, 20, 225))
                .stroke(Stroke::new(1.0_f32, Color32::from_rgb(124, 58, 237)))
                .corner_radius(7.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    ui.set_width(208.0);
                    ui.label(
                        RichText::new(format!("CONTRACT · {}", contract.category.name()))
                            .strong()
                            .color(Color32::from_rgb(196, 181, 253)),
                    );
                    ui.add(
                        egui::ProgressBar::new(
                            (contract.progress_seconds / contract.required_seconds.max(1.0))
                                .clamp(0.0, 1.0),
                        )
                        .text(format!(
                            "{:.0}/{:.0}s · {:.0}s left",
                            contract.progress_seconds,
                            contract.required_seconds,
                            contract.time_limit_seconds
                        )),
                    );
                });
        });
}

fn draw_pinned_training(context: &Context, simulation: &Simulation, config: &GameConfig) {
    if !config.training_hud_pinned {
        return;
    }
    let remaining = simulation
        .model_lab
        .active()
        .map(|model| (model.required_seconds - model.progress_seconds).max(0.0))
        .or_else(|| {
            simulation
                .active_training()
                .map(|(_, progress, required)| (required - progress).max(0.0))
        });
    let Some(remaining) = remaining else {
        return;
    };
    egui::Area::new("pinned_training_hud".into())
        .anchor(egui::Align2::LEFT_BOTTOM, Vec2::new(190.0, -18.0))
        .interactable(false)
        .show(context, |ui| {
            pill(ui, |ui| {
                ui.label(
                    RichText::new(format!("TRAINING · {}", format_time(remaining)))
                        .strong()
                        .color(Color32::from_rgb(34, 211, 238)),
                );
            });
        });
}

fn draw_frame_time_graph(ui: &mut egui::Ui, samples: &[f32]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(220.0, 42.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, Color32::from_rgb(13, 17, 26));
    if samples.len() < 2 {
        return;
    }
    let max_ms = samples.iter().copied().fold(16.7_f32, f32::max).max(1.0);
    let points = samples
        .iter()
        .enumerate()
        .map(|(index, sample)| {
            let x = rect.left() + index as f32 / (samples.len() - 1) as f32 * rect.width();
            let y = rect.bottom() - (sample / max_ms).clamp(0.0, 1.0) * rect.height();
            egui::pos2(x, y)
        })
        .collect::<Vec<_>>();
    painter.add(egui::Shape::line(
        points,
        Stroke::new(1.5_f32, Color32::from_rgb(34, 211, 238)),
    ));
}

fn draw_contracts(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    if let Some(active) = simulation.active_contract.as_ref() {
        ui.label(format!(
            "ACTIVE: {} · {}  ·  {:.0}/{:.0}s qualified",
            active.category.name(),
            active.kind.name(),
            active.progress_seconds,
            active.required_seconds
        ));
        ui.label(format!(
            "Time remaining {:.0}s  ·  Need {:.0} TFLOPS, {:.0}% uptime, ≤{:.0}ms",
            active.time_limit_seconds,
            active.required_tflops,
            active.minimum_uptime,
            active.maximum_latency_ms
        ));
        if let Some(region) = active.required_region {
            ui.label(format!("Geo-lock: {}", region.spec().name));
        }
        if active.recurring {
            ui.label(format!(
                "Recurring retainer · cycle {:.0}s · SLA breach cooldown {:.0}s",
                active.retainer_cycle_seconds, active.breach_cooldown_seconds
            ));
        }
        ui.add(egui::ProgressBar::new(
            (active.progress_seconds / active.required_seconds).clamp(0.0, 1.0),
        ));
    } else {
        ui.label("Accept a sustained compute contract.");
        for (index, offer) in simulation.contract_offers.iter().enumerate() {
            contract_offer(ui, state, index, offer, simulation);
        }
    }
    ui.separator();
    ui.label(format!(
        "Client satisfaction: {:.0}% · Reputation: {}",
        simulation.contract_management.client_satisfaction, simulation.reputation
    ));
    let mut pinned = simulation.contract_management.pinned_hud;
    if ui
        .checkbox(&mut pinned, "Pin active contract progress to map")
        .changed()
    {
        state.pending_action = Some(UiAction::PinContractHud(pinned));
    }
    let mut auto_accept = simulation.contract_management.auto_accept_enabled;
    if ui
        .checkbox(&mut auto_accept, "Auto-accept qualifying offers")
        .changed()
    {
        state.pending_action = Some(UiAction::ConfigureContractAutoAccept(
            auto_accept,
            simulation.contract_management.minimum_reward_per_second,
            simulation.contract_management.maximum_auto_accept_stars,
        ));
    }
    let mut reward_floor = simulation.contract_management.minimum_reward_per_second;
    if ui
        .add(egui::Slider::new(&mut reward_floor, 0.0..=200.0).text("Auto-accept $/sec"))
        .changed()
    {
        state.pending_action = Some(UiAction::ConfigureContractAutoAccept(
            auto_accept,
            reward_floor,
            simulation.contract_management.maximum_auto_accept_stars,
        ));
    }
    let mut maximum_stars = simulation.contract_management.maximum_auto_accept_stars;
    if ui
        .add(egui::Slider::new(&mut maximum_stars, 1..=5).text("Maximum risk stars"))
        .changed()
    {
        state.pending_action = Some(UiAction::ConfigureContractAutoAccept(
            auto_accept,
            reward_floor,
            maximum_stars,
        ));
    }
    let grants_available = simulation.reputation
        >= simulation
            .contract_management
            .black_box_grants_claimed
            .saturating_add(1)
            .saturating_mul(500);
    ui.horizontal(|ui| {
        ui.label(format!(
            "Black-box grants claimed: {}",
            simulation.contract_management.black_box_grants_claimed
        ));
        if ui
            .add_enabled(grants_available, egui::Button::new("CLAIM GRANT"))
            .clicked()
        {
            state.pending_action = Some(UiAction::ClaimBlackBoxGrant);
        }
    });
    ui.label("MILESTONE TROPHIES");
    for trophy in crate::sim::TrophyKind::ALL {
        let earned = simulation.contract_management.trophies.contains(&trophy);
        ui.colored_label(
            if earned {
                Color32::from_rgb(250, 204, 21)
            } else {
                Color32::from_rgb(101, 111, 129)
            },
            format!("{} {}", if earned { "★" } else { "☆" }, trophy.name()),
        );
    }
}

fn contract_offer(
    ui: &mut egui::Ui,
    state: &mut UiState,
    index: usize,
    offer: &Contract,
    simulation: &Simulation,
) {
    ui.group(|ui| {
        ui.label(format!(
            "{} · {} · {:.0} TFLOPS · {:.0}% uptime · ≤{:.0}ms",
            offer.category.name(),
            "★".repeat(offer.difficulty_stars.clamp(1, 5) as usize),
            offer.required_tflops,
            offer.minimum_uptime,
            offer.maximum_latency_ms
        ));
        ui.label(format!(
            "Sustain {:.0}s within {:.0}s · +${:.0} · +{} REP",
            offer.required_seconds,
            offer.time_limit_seconds,
            offer.credits_reward,
            offer.reputation_reward
        ));
        if offer.emergency {
            ui.colored_label(
                Color32::from_rgb(248, 113, 113),
                "FLASH EMERGENCY · strict uninterrupted SLA",
            );
        }
        if offer.recurring {
            ui.colored_label(
                Color32::from_rgb(34, 211, 238),
                format!(
                    "RECURRING RETAINER · {:.0}s per cycle",
                    offer.retainer_cycle_seconds
                ),
            );
        }
        let region_ready = offer
            .required_region
            .is_none_or(|region| simulation.node(region).owned);
        if let Some(region) = offer.required_region {
            ui.colored_label(
                if region_ready {
                    Color32::from_rgb(74, 222, 128)
                } else {
                    Color32::from_rgb(245, 158, 11)
                },
                format!("GEO-LOCK: {} hub", region.spec().name),
            );
        }
        let tech_ready = offer
            .required_tech
            .map_or(true, |tech| simulation.tech_is_unlocked(tech));
        if let Some(tech) = offer.required_tech {
            ui.colored_label(
                if tech_ready {
                    Color32::from_rgb(74, 222, 128)
                } else {
                    Color32::from_rgb(245, 158, 11)
                },
                format!("BID GATE: {} research", tech.name()),
            );
        }
        if ui
            .add_enabled(
                simulation.active_contract.is_none() && tech_ready && region_ready,
                egui::Button::new("ACCEPT CONTRACT"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::AcceptContract(index));
        }
    });
}

fn draw_staff(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    let staff = &simulation.staff_management;
    ui.label(format!(
        "HQ OFFICE · {} / {} specialists · Lv. {}",
        staff.roster.len(),
        simulation.staff_cap(),
        staff.office_level
    ));
    ui.horizontal(|ui| {
        if ui
            .add_enabled(staff.office_level < 5, egui::Button::new("EXPAND OFFICE"))
            .clicked()
        {
            state.pending_action = Some(UiAction::UpgradeStaffOffice);
        }
        if ui.button("REFRESH CANDIDATES · $5K").clicked() {
            state.pending_action = Some(UiAction::RefreshCandidates);
        }
    });

    let mut salary = staff.salary_multiplier;
    if ui
        .add(egui::Slider::new(&mut salary, 0.75..=2.5).text("Salary / retention"))
        .changed()
    {
        state.pending_action = Some(UiAction::SetStaffSalary(salary));
    }
    let mut crunch = staff.crunch_mode;
    if ui
        .checkbox(&mut crunch, "Crunch mode (+25% output, burnout risk)")
        .changed()
    {
        state.pending_action = Some(UiAction::SetStaffCrunch(crunch));
    }
    let mut academy = staff.academy_enabled;
    if ui
        .checkbox(&mut academy, "Academy: train junior staff")
        .changed()
    {
        state.pending_action = Some(UiAction::SetStaffAcademy(academy));
    }
    let mut auto_recruit = staff.auto_recruit;
    if ui
        .checkbox(&mut auto_recruit, "Recruit automatically when a slot opens")
        .changed()
    {
        state.pending_action = Some(UiAction::SetStaffAutoRecruit(auto_recruit));
    }
    if staff.strike_remaining_seconds > 0.0 {
        ui.colored_label(
            Color32::from_rgb(248, 113, 113),
            format!(
                "STAFF STRIKE · {:.0}s remaining",
                staff.strike_remaining_seconds
            ),
        );
    }

    ui.separator();
    ui.heading("HIRING POOL");
    ui.small(format!(
        "Rarity tiers: {}",
        StaffRarity::ALL
            .iter()
            .map(|rarity| rarity.name())
            .collect::<Vec<_>>()
            .join(" · ")
    ));
    if staff.candidates.is_empty() {
        ui.label("No candidates currently available. Recruiter refresh costs $5,000.");
    }
    for candidate in &staff.candidates {
        let member = &candidate.member;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!(
                "{} · {} {} · {} · signing ${:.0}",
                member.name,
                member.rarity.name(),
                member.kind.name(),
                member.perk.name(),
                candidate.signing_bonus
            ));
            if ui
                .add_enabled(
                    staff.roster.len() < simulation.staff_cap() as usize
                        && simulation.credits >= candidate.signing_bonus,
                    egui::Button::new("HIRE"),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::HireCandidate(member.id));
            }
        });
    }

    ui.separator();
    ui.heading(format!("ROSTER · {} hired", staff.roster.len()));
    if staff.roster.is_empty() {
        ui.label("Hire from the pool or recruit a specialist below.");
    }
    for member in &staff.roster {
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} · {}", member.name, member.rarity.name())).strong(),
                );
                ui.label(format!("{} · {}", member.kind.name(), member.perk.name()));
                if ui.button("LAY OFF").clicked() {
                    state.pending_action = Some(UiAction::LayOffStaff(member.id));
                }
            });
            ui.label(format!(
                "Morale {:.0}% · Burnout {:.0}% · Level {}",
                member.morale, member.burnout, member.level
            ));
            let selected_region = member.assigned_region;
            let assignment_label = selected_region.map_or_else(
                || "Global / HQ".to_owned(),
                |region| region.spec().name.to_owned(),
            );
            let mut assignment = selected_region;
            egui::ComboBox::from_id_salt(("staff-region", member.id))
                .selected_text(assignment_label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut assignment, None, "Global / HQ");
                    for region in RegionId::ALL {
                        if simulation.node(region).owned {
                            ui.selectable_value(&mut assignment, Some(region), region.spec().name);
                        }
                    }
                });
            if assignment != selected_region {
                state.pending_action = Some(UiAction::AssignStaff(member.id, assignment));
            }
            let selected_executive = member.executive_role;
            let executive_label = selected_executive.map_or("No C-suite role", ExecutiveRole::name);
            let mut executive = selected_executive;
            egui::ComboBox::from_id_salt(("staff-executive", member.id))
                .selected_text(executive_label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut executive, None, "No C-suite role");
                    for role in ExecutiveRole::ALL {
                        ui.selectable_value(&mut executive, Some(role), role.name());
                    }
                });
            if executive != selected_executive {
                state.pending_action = Some(UiAction::AssignExecutive(member.id, executive));
            }
        });
    }

    ui.separator();
    ui.label("DIRECT HIRE");
    for kind in StaffKind::ALL {
        let cost = simulation.staff_cost(kind);
        ui.horizontal(|ui| {
            ui.label(format!("{} · ${cost:.0}", kind.name()));
            if ui
                .add_enabled(
                    staff.roster.len() < simulation.staff_cap() as usize
                        && simulation.credits >= cost,
                    egui::Button::new("HIRE"),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::HireStaff(kind));
            }
        });
    }
}

fn draw_market(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.label(format!(
        "Global share  {:.1}%   ·   Valuation  ${:.0}",
        simulation.market_share_percent(),
        simulation.valuation()
    ));
    ui.label(format!(
        "Network SLA {:.1}%  ·  Average latency {:.0} ms",
        simulation.uptime_percent(),
        simulation.latency_ms()
    ));
    ui.separator();
    ui.label("API PRICE · USD / MILLION TOKENS");
    let mut price = simulation.market.api_price;
    if ui
        .add(egui::Slider::new(&mut price, 1.0..=100.0).suffix(" USD"))
        .changed()
    {
        state.pending_action = Some(UiAction::SetMarketPrice(price));
    }
    ui.label("Lower prices win traffic; strong ELO and live capacity protect premium pricing.");
    let mut difficulty = simulation.market.difficulty;
    egui::ComboBox::from_label("Rival difficulty")
        .selected_text(difficulty.name())
        .show_ui(ui, |ui| {
            for candidate in RivalDifficulty::ALL {
                ui.selectable_value(&mut difficulty, candidate, candidate.name());
            }
        });
    if difficulty != simulation.market.difficulty {
        state.pending_action = Some(UiAction::SetRivalDifficulty(difficulty));
    }
    let max_revenue = simulation
        .rivals
        .iter()
        .filter(|rival| rival.active)
        .map(|rival| rival.revenue_per_second)
        .sum::<f64>()
        + simulation.net_income_per_second().max(0.0);
    ui.label("REVENUE SHARE");
    ui.add(
        egui::ProgressBar::new(if max_revenue > 0.0 {
            (simulation.net_income_per_second().max(0.0) / max_revenue).clamp(0.0, 1.0) as f32
        } else {
            0.0
        })
        .text(format!(
            "NEURAL CORE  ${:.2}/s",
            simulation.net_income_per_second()
        )),
    );
    draw_revenue_pie(ui, simulation, max_revenue);
    for rival in simulation.rivals.iter().filter(|rival| rival.active) {
        ui.add(
            egui::ProgressBar::new(if max_revenue > 0.0 {
                (rival.revenue_per_second / max_revenue).clamp(0.0, 1.0) as f32
            } else {
                0.0
            })
            .text(format!(
                "{}  ${:.2}/s",
                rival.name, rival.revenue_per_second
            )),
        );
    }
    ui.label("VALUATION · EMPIRE VS RIVALS");
    let (chart_rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 84.0), egui::Sense::hover());
    let painter = ui.painter_at(chart_rect);
    painter.rect_filled(chart_rect, 4.0, Color32::from_rgb(7, 9, 15));
    let history = &simulation.market.valuation_history;
    if history.len() > 1 {
        let max_value = history
            .iter()
            .flat_map(|point| {
                std::iter::once(point.player)
                    .chain(point.rivals.iter().copied())
                    .map(|value| value.max(1.0).log10())
            })
            .fold(0.0_f64, f64::max)
            .max(1.0);
        let y = |value: f64| {
            chart_rect.bottom() - chart_rect.height() * (value.max(1.0).log10() / max_value) as f32
        };
        for index in 0..history.len() - 1 {
            let x0 =
                chart_rect.left() + chart_rect.width() * index as f32 / (history.len() - 1) as f32;
            let x1 = chart_rect.left()
                + chart_rect.width() * (index + 1) as f32 / (history.len() - 1) as f32;
            painter.line_segment(
                [
                    egui::pos2(x0, y(history[index].player)),
                    egui::pos2(x1, y(history[index + 1].player)),
                ],
                Stroke::new(2.0_f32, Color32::from_rgb(167, 139, 250)),
            );
            for rival_index in 0..simulation.rivals.len().min(3) {
                let value0 = history[index]
                    .rivals
                    .get(rival_index)
                    .copied()
                    .unwrap_or(1.0);
                let value1 = history[index + 1]
                    .rivals
                    .get(rival_index)
                    .copied()
                    .unwrap_or(1.0);
                let rival = &simulation.rivals[rival_index];
                painter.line_segment(
                    [egui::pos2(x0, y(value0)), egui::pos2(x1, y(value1))],
                    Stroke::new(
                        1.0_f32,
                        Color32::from_rgb(rival.color[0], rival.color[1], rival.color[2]),
                    ),
                );
            }
        }
    }
    ui.separator();
    ui.label(format!(
        "League: {}  ·  Prestige shards: {}",
        league_name(simulation.valuation()),
        simulation.prestige_shards
    ));
    if ui
        .add_enabled(
            simulation.prestige_available(),
            egui::Button::new("PRESTIGE FOR SHARDS"),
        )
        .clicked()
    {
        state.pending_action = Some(UiAction::Prestige);
    }
    ui.label(format!(
        "Buyback boost: {:.0}%{}",
        simulation.market.buyback_compute_bonus * 100.0,
        if simulation.market.buyback_remaining_seconds > 0.0 {
            format!(" · {:.0}s", simulation.market.buyback_remaining_seconds)
        } else {
            String::new()
        }
    ));
}

fn draw_consortium(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.label(format!(
        "Consortium reputation: {}  ·  Share: {:.1}%",
        simulation.reputation,
        simulation.market_share_percent()
    ));
    ui.heading("GLOBAL MEGAPROJECTS");
    for kind in ProjectKind::ALL {
        if let Some(project) = simulation
            .consortium_projects
            .iter()
            .find(|project| project.kind == kind)
        {
            let status = if project.completed {
                "COMPLETE".to_owned()
            } else if project.active {
                format!("STAGE {}/3 · ACTIVE", project.stage)
            } else {
                format!(
                    "Fund ${:.0} · requires {} REP",
                    kind.funding_cost(),
                    match kind {
                        ProjectKind::GlobalWeatherTwin => 25,
                        ProjectKind::ProteinFoldingGrid => 75,
                        ProjectKind::LunarRelay => 180,
                    }
                )
            };
            ui.group(|ui| {
                ui.label(RichText::new(kind.name()).strong());
                ui.label(format!(
                    "{status} · {:.0} TFLOPS sustained · reward ${:.0}",
                    kind.compute_requirement(),
                    kind.reward()
                ));
                if project.active {
                    let stage_requirement = kind.compute_requirement() / 3.0;
                    ui.add(
                        egui::ProgressBar::new(
                            ((f32::from(project.stage) + project.progress / stage_requirement)
                                / 3.0)
                                .clamp(0.0, 1.0),
                        )
                        .text(format!("Stage {} / 3", project.stage + 1)),
                    );
                } else if !project.completed {
                    let reputation_required = match kind {
                        ProjectKind::GlobalWeatherTwin => 25,
                        ProjectKind::ProteinFoldingGrid => 75,
                        ProjectKind::LunarRelay => 180,
                    };
                    if ui
                        .add_enabled(
                            simulation.credits >= kind.funding_cost()
                                && simulation.reputation >= reputation_required
                                && !simulation.consortium_projects.iter().any(|p| p.active),
                            egui::Button::new("FUND PROJECT"),
                        )
                        .clicked()
                    {
                        state.pending_action = Some(UiAction::StartConsortiumProject(kind));
                    }
                }
            });
        }
    }
    ui.separator();
    if let Some(venture) = &simulation.market.joint_venture {
        let partner = simulation
            .rivals
            .get(venture.rival_index)
            .map_or("partner", |rival| rival.name.as_str());
        ui.label(format!(
            "Joint venture with {partner}: {:.0}s remaining",
            venture.remaining_seconds
        ));
    } else {
        ui.label(
            "Co-fund a 3-minute research venture for $10K; completion grants cash and reputation.",
        );
        for (index, rival) in simulation
            .rivals
            .iter()
            .enumerate()
            .filter(|(_, r)| r.active)
        {
            if ui
                .add_enabled(
                    simulation.credits >= 10_000.0,
                    egui::Button::new(format!("JOINT VENTURE · {}", rival.name)),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::StartJointVenture(index));
                break;
            }
        }
    }
    ui.separator();
    if let Some(alliance) = &simulation.market.alliance {
        let partner = simulation
            .rivals
            .get(alliance.rival_index)
            .map_or("partner", |rival| rival.name.as_str());
        ui.label(format!(
            "Leasing {:.0} TFLOPS from {partner} · {:.0}s",
            alliance.compute_tflops, alliance.remaining_seconds
        ));
    } else {
        ui.label("Lease 20% of a partner's operational compute for 120 seconds.");
        for (index, rival) in simulation
            .rivals
            .iter()
            .enumerate()
            .filter(|(_, r)| r.active)
        {
            if ui
                .button(format!("LEASE COMPUTE · {}", rival.name))
                .clicked()
            {
                state.pending_action = Some(UiAction::StartComputeAlliance(index));
                break;
            }
        }
    }
}

fn draw_auctions(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.heading("ENTERPRISE CONTRACTS");
    for (index, contract) in simulation.market.market_contracts.iter().enumerate() {
        ui.group(|ui| {
            ui.label(RichText::new(&contract.title).strong());
            ui.label(format!(
                "${:.0} payout · {:.0} TFLOPS · ≤{:.0} ms",
                contract.payout, contract.compute_required, contract.max_latency_ms
            ));
            match contract.bidder {
                Some(bidder) if bidder == usize::MAX => {
                    ui.label(format!(
                        "YOUR BID · {:.0}s sustained service",
                        contract.progress_seconds
                    ));
                }
                Some(rival_index) => {
                    let name = simulation
                        .rivals
                        .get(rival_index)
                        .map_or("Rival", |rival| rival.name.as_str());
                    ui.label(format!("Awarded to {name}"));
                }
                None => {
                    ui.label(format!("Closes in {:.0}s", contract.remaining_seconds));
                    if ui
                        .add_enabled(
                            simulation.credits >= contract.payout * 0.1
                                && simulation.tokens_per_second() > 0.0,
                            egui::Button::new(format!(
                                "BID · ${:.0} DEPOSIT",
                                contract.payout * 0.1
                            )),
                        )
                        .clicked()
                    {
                        state.pending_action = Some(UiAction::BidMarketContract(index));
                    }
                }
            }
        });
    }
    ui.separator();
    if simulation.market.chip_auction_remaining_seconds > 0.0 {
        let shipment_cost =
            15_000.0 + simulation.build_cost(RegionId::TokyoHq, BuildingKind::GpuRack);
        if let Some(index) = simulation.market.chip_auction_rival {
            let name = simulation
                .rivals
                .get(index)
                .map_or("A rival", |rival| rival.name.as_str());
            ui.label(format!("{name} is currently leading the shipment auction."));
        }
        ui.label(format!(
            "GPU shortage shipment · {:.0}s · ${shipment_cost:.0} installed",
            simulation.market.chip_auction_remaining_seconds,
        ));
        if ui
            .add_enabled(
                simulation.credits >= shipment_cost,
                egui::Button::new("SECURE CHIP SHIPMENT"),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::BidChipAuction);
        }
    } else {
        ui.label(format!(
            "GPU spot price multiplier: {:.1}×",
            if simulation.market.gpu_shortage_remaining_seconds > 0.0 {
                2.0
            } else {
                1.0
            }
        ));
    }
}

fn draw_market_news(ui: &mut egui::Ui, state: &UiState, simulation: &Simulation) {
    ui.heading("GLOBAL MARKET WIRE");
    for headline in &simulation.market.headlines {
        let age = if headline.seconds_ago < 60.0 {
            format!("{:.0}s", headline.seconds_ago)
        } else {
            format!("{:.0}m", headline.seconds_ago / 60.0)
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("[{age}]"))
                    .small()
                    .color(Color32::from_rgb(120, 130, 148)),
            );
            ui.label(RichText::new(&headline.text).color(Color32::from_rgb(
                headline.color[0],
                headline.color[1],
                headline.color[2],
            )));
        });
    }
    ui.separator();
    ui.heading("NOTIFICATION CENTER");
    if state.notification_history.is_empty() {
        ui.label("No alerts yet.");
    }
    for notification in state.notification_history.iter().rev().take(50) {
        ui.label(notification);
    }
}

fn draw_shop(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.label("Corporate growth and public-relations initiatives.");
    for campaign in [
        PrCampaign::Keynote,
        PrCampaign::Benchmark,
        PrCampaign::AdBlitz,
    ] {
        ui.horizontal(|ui| {
            ui.label(campaign.name());
            if ui
                .add_enabled(
                    simulation.credits >= campaign.cost()
                        && simulation.market.pr_campaign_remaining_seconds <= 0.0,
                    egui::Button::new(format!(
                        "${:.0} · +{:.0}% demand",
                        campaign.cost(),
                        campaign.demand_bonus() * 100.0
                    )),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::LaunchPrCampaign(campaign));
            }
        });
    }
    if ui
        .add_enabled(
            simulation.credits >= 5_000.0 && simulation.market.buyback_remaining_seconds <= 0.0,
            egui::Button::new("BUY BACK EQUITY · $5,000 · +5% compute"),
        )
        .clicked()
    {
        state.pending_action = Some(UiAction::BuyBackEquity(5_000.0));
    }
    ui.separator();
    ui.label("Invest in rival startups. Returns track their growth.");
    for (index, rival) in simulation
        .rivals
        .iter()
        .enumerate()
        .filter(|(_, r)| r.active)
    {
        if ui
            .add_enabled(
                simulation.credits >= 1_000.0,
                egui::Button::new(format!("INVEST $1,000 · {}", rival.name)),
            )
            .clicked()
        {
            state.pending_action = Some(UiAction::InvestInRival(index, 1_000.0));
        }
    }
    section7::draw_section7_shop(ui, state, simulation);
    section8::draw_section8_shop_and_endgame(ui, state, simulation);
}

fn draw_leaders(ui: &mut egui::Ui, state: &mut UiState, simulation: &Simulation) {
    ui.label(format!(
        "Your market share: {:.2}%",
        simulation.market_share_percent()
    ));
    let player_elo = simulation
        .model_lab
        .models
        .iter()
        .filter(|model| model.status == ModelStatus::Ready)
        .map(|model| model.elo)
        .max()
        .unwrap_or(800);
    ui.label(format!("Your best model ELO: {player_elo}"));
    let mut ranking = simulation.rivals.iter().enumerate().collect::<Vec<_>>();
    ranking.sort_by(|(_, left), (_, right)| {
        right
            .models
            .iter()
            .map(|model| model.elo)
            .max()
            .unwrap_or(0)
            .cmp(&left.models.iter().map(|model| model.elo).max().unwrap_or(0))
    });
    for (rank, (index, rival)) in ranking.into_iter().enumerate() {
        let best_model = rival.models.iter().max_by_key(|model| model.elo);
        ui.group(|ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("#{}  {}  {}", rank + 2, rival.logo, rival.name))
                        .color(Color32::from_rgb(
                            rival.color[0],
                            rival.color[1],
                            rival.color[2],
                        ))
                        .strong(),
                );
                if !rival.active {
                    ui.label("ACQUIRED");
                }
            });
            ui.label(format!(
                "${:.0} valuation · ${:.2}/s · {} hubs · {} talent",
                rival.valuation,
                rival.revenue_per_second,
                simulation
                    .rival_data_center_count(index)
                    .unwrap_or_default(),
                rival.talent
            ));
            if let Some(model) = best_model {
                ui.label(format!(
                    "{} {} · ELO {} · API ${:.0}/M · {}",
                    model.name,
                    model.version,
                    model.elo,
                    rival.api_price,
                    rival.strategy.name()
                ));
            }
            if rival.active {
                if let Some(quote) = state.rival_quotes.get(&index) {
                    ui.label(RichText::new(quote).italics().color(Color32::LIGHT_BLUE));
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.button("GET RIVAL TRANSMISSION").clicked() {
                        state.pending_action = Some(UiAction::RequestRivalQuote(index));
                    }
                    if ui.button("COUNTER-POACH").clicked() {
                        state.pending_action = Some(UiAction::CounterPoach(index));
                    }
                    if ui.button("LEASE COMPUTE").clicked() {
                        state.pending_action = Some(UiAction::StartComputeAlliance(index));
                    }
                    if ui
                        .add_enabled(
                            simulation.valuation() >= rival.valuation * 3.0,
                            egui::Button::new("ACQUIRE"),
                        )
                        .clicked()
                    {
                        state.pending_action = Some(UiAction::AcquireRival(index));
                    }
                });
            }
        });
    }
    if let Some(offer) = &simulation.market.pending_poach {
        let name = simulation
            .rivals
            .get(offer.rival_index)
            .map_or("A rival", |rival| rival.name.as_str());
        ui.separator();
        ui.label(format!(
            "{name} offers ${:.0} for your {} · {:.0}s",
            offer.salary_offer,
            offer.staff.name(),
            offer.remaining_seconds
        ));
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    simulation.credits >= offer.salary_offer,
                    egui::Button::new("MATCH & RETAIN"),
                )
                .clicked()
            {
                state.pending_action = Some(UiAction::RespondToPoach(true));
            }
            if ui.button("LET THEM GO").clicked() {
                state.pending_action = Some(UiAction::RespondToPoach(false));
            }
        });
    }
}

fn draw_revenue_pie(ui: &mut egui::Ui, simulation: &Simulation, total_revenue: f64) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(70.0), egui::Sense::hover());
    let center = rect.center();
    let radius = rect.width().min(rect.height()) * 0.46;
    let mut slices = vec![(
        simulation.net_income_per_second().max(0.0),
        Color32::from_rgb(167, 139, 250),
    )];
    slices.extend(
        simulation
            .rivals
            .iter()
            .filter(|rival| rival.active)
            .map(|rival| {
                (
                    rival.revenue_per_second.max(0.0),
                    Color32::from_rgb(rival.color[0], rival.color[1], rival.color[2]),
                )
            }),
    );
    let mut start = -std::f32::consts::FRAC_PI_2;
    for (value, color) in slices {
        if total_revenue <= 0.0 || value <= 0.0 {
            continue;
        }
        let end = start + std::f32::consts::TAU * (value / total_revenue) as f32;
        let steps = (((end - start).abs() * 12.0).ceil() as usize).clamp(2, 48);
        let mut points = Vec::with_capacity(steps + 2);
        points.push(center);
        for step in 0..=steps {
            let angle = start + (end - start) * step as f32 / steps as f32;
            points.push(center + Vec2::new(angle.cos(), angle.sin()) * radius);
        }
        ui.painter()
            .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        start = end;
    }
    ui.label("Revenue share");
}

fn league_name(valuation: f64) -> &'static str {
    if valuation >= 10_000_000.0 {
        "AGI Hegemon"
    } else if valuation >= 1_000_000.0 {
        "Hyperscaler"
    } else if valuation >= 250_000.0 {
        "Unicorn"
    } else {
        "Startup"
    }
}

fn draw_node_labels(context: &Context, labels: &[MapNodeLabel], colorblind_mode: ColorblindMode) {
    let pixels_per_point = context.pixels_per_point();
    let mut occupied = Vec::new();
    let bounds = context.screen_rect();
    for label in labels {
        let default_color = if label.rival.is_some() {
            Color32::from_rgb(label.color[0], label.color[1], label.color[2])
        } else {
            match label.health {
                NodeHealth::Locked => Color32::from_rgb(105, 114, 130),
                NodeHealth::Healthy if label.id == RegionId::TokyoHq => {
                    Color32::from_rgb(189, 148, 255)
                }
                NodeHealth::Healthy => Color32::from_rgb(196, 181, 253),
                NodeHealth::Throttling => Color32::from_rgb(245, 158, 11),
                NodeHealth::Overheating => Color32::from_rgb(239, 68, 68),
            }
        };
        let color = if label.rival.is_some() {
            default_color
        } else {
            accessible_node_color(default_color, label.health, colorblind_mode)
        };
        let badge_size = Vec2::new(
            92.0,
            if label.rival.is_some() || !label.site.is_empty() {
                44.0
            } else {
                30.0
            },
        );
        let center = egui::pos2(
            label.screen_position[0] / pixels_per_point,
            label.screen_position[1] / pixels_per_point,
        );
        let Some(badge_rect) = find_badge_position(center, badge_size, &occupied, bounds) else {
            continue;
        };
        occupied.push(badge_rect);
        egui::Area::new(egui::Id::new((
            "map_node_badge",
            label.id,
            label.site,
            label.rival.as_deref(),
        )))
        .fixed_pos(badge_rect.min)
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(context, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgba_unmultiplied(7, 9, 15, 222))
                .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.72)))
                .corner_radius(6.0)
                .inner_margin(egui::Margin::symmetric(6, 3))
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        if !label.site.is_empty() {
                            ui.label(
                                RichText::new(label.site.to_ascii_uppercase())
                                    .size(8.0)
                                    .color(Color32::from_rgb(136, 148, 169)),
                            );
                        }
                        if let Some(rival) = &label.rival {
                            ui.label(RichText::new(rival).size(9.0).strong().color(color));
                            ui.label(
                                RichText::new(format!("RIVAL · Lv. {}", label.level))
                                    .size(8.0)
                                    .color(Color32::from_rgb(180, 190, 205)),
                            );
                        } else if !label.owned {
                            ui.label(RichText::new("LOCKED").size(9.0).strong().color(color));
                        } else if label.id == RegionId::TokyoHq {
                            ui.label(RichText::new("HQ • Tokyo").size(9.0).strong().color(color));
                            ui.label(
                                RichText::new(format!("Lv. {}", label.level))
                                    .size(8.0)
                                    .color(Color32::from_rgb(196, 181, 253)),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!("Lv. {}", label.level))
                                    .size(9.0)
                                    .strong()
                                    .color(color),
                            );
                        }
                    });
                });
        });
    }
}

fn find_badge_position(
    center: Pos2,
    size: Vec2,
    occupied: &[egui::Rect],
    bounds: egui::Rect,
) -> Option<egui::Rect> {
    let desired = center - Vec2::new(size.x * 0.5, size.y + 3.0);
    let offsets = [
        Vec2::ZERO,
        Vec2::new(0.0, -size.y - 6.0),
        Vec2::new(0.0, size.y + 6.0),
        Vec2::new(-size.x * 0.6, -size.y * 0.5),
        Vec2::new(size.x * 0.6, -size.y * 0.5),
        Vec2::new(-size.x * 0.6, size.y * 0.5),
        Vec2::new(size.x * 0.6, size.y * 0.5),
        Vec2::new(0.0, -2.0 * (size.y + 6.0)),
        Vec2::new(0.0, 2.0 * (size.y + 6.0)),
    ];
    for offset in offsets {
        let max_x = (bounds.right() - size.x).max(bounds.left());
        let max_y = (bounds.bottom() - size.y).max(bounds.top());
        let min = Pos2::new(
            (desired.x + offset.x).clamp(bounds.left(), max_x),
            (desired.y + offset.y).clamp(bounds.top(), max_y),
        );
        let candidate = egui::Rect::from_min_size(min, size);
        if !occupied.iter().any(|rect| rect.intersects(candidate)) {
            return Some(candidate);
        }
    }
    None
}

fn accessible_node_color(default: Color32, health: NodeHealth, mode: ColorblindMode) -> Color32 {
    let rgb = match (mode, health) {
        (ColorblindMode::Off, _) => return default,
        (ColorblindMode::Deuteranopia, NodeHealth::Healthy) => [34, 211, 238],
        (ColorblindMode::Deuteranopia, NodeHealth::Throttling) => [250, 204, 21],
        (ColorblindMode::Deuteranopia, NodeHealth::Overheating) => [232, 121, 249],
        (ColorblindMode::Protanopia, NodeHealth::Healthy) => [56, 189, 248],
        (ColorblindMode::Protanopia, NodeHealth::Throttling) => [251, 191, 36],
        (ColorblindMode::Protanopia, NodeHealth::Overheating) => [192, 132, 252],
        (ColorblindMode::Tritanopia, NodeHealth::Healthy) => [74, 222, 128],
        (ColorblindMode::Tritanopia, NodeHealth::Throttling) => [244, 114, 182],
        (ColorblindMode::Tritanopia, NodeHealth::Overheating) => [248, 113, 113],
        (_, NodeHealth::Locked) => [148, 163, 184],
    };
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}
fn purchase_button(
    state: &mut UiState,
    ui: &mut egui::Ui,
    simulation: &Simulation,
    id: RegionId,
    kind: BuildingKind,
    label: &str,
) {
    let cost = simulation.build_cost(id, kind);
    let node = simulation.node(id);
    let available = match kind {
        BuildingKind::GpuRack => node.racks < floor_slots(node.floor_phase),
        BuildingKind::CoolingUnit => node.cooling_units < 100,
        BuildingKind::Uplink => node.uplinks < 20,
    };
    if ui
        .add_enabled(
            available && simulation.credits >= cost,
            egui::Button::new(format!("{label}  ·  ${cost:.0}")),
        )
        .clicked()
    {
        state.pending_action = Some(UiAction::Build(id, kind));
    }
}

fn draw_hover_tooltip(context: &Context, simulation: &Simulation, hovered: Option<RegionId>) {
    let (Some(id), Some(pointer)) = (hovered, context.pointer_hover_pos()) else {
        return;
    };
    let spec = id.spec();
    let stats = simulation.node_stats(id);
    egui::Area::new("map_node_tooltip".into())
        .fixed_pos(pointer + Vec2::new(18.0, 18.0))
        .order(egui::Order::Tooltip)
        .show(context, |ui| {
            pill(ui, |ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(spec.name).strong());
                    ui.label(spec.country);
                    ui.label(format!(
                        "Level {} · Uptime {:.2}%",
                        simulation.node(id).level,
                        uptime_percent(simulation)
                    ));
                    let node = simulation.node(id);
                    if node.weather_remaining_seconds > 0.0 {
                        ui.colored_label(
                            Color32::from_rgb(251, 146, 60),
                            format!(
                                "HEATWAVE +{:.0}°C · {:.0}s",
                                node.weather_delta_c, node.weather_remaining_seconds
                            ),
                        );
                    }
                    ui.label(format!("Power  {:.1} kW", stats.power_kw));
                    ui.label(format!("Temp  {:.1} °C", stats.temperature_c));
                    ui.label(format!("TPS  {:.0}", stats.tokens_per_second));
                    ui.label(format!("Net  ${:+.2}/s", stats.net_income_per_second));
                });
            });
        });
}

fn draw_settings(
    context: &Context,
    state: &mut UiState,
    config: &mut GameConfig,
    simulation: &Simulation,
) {
    egui::CentralPanel::default().show(context, |ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            ui.heading(
                RichText::new("COMMAND CENTER SETTINGS")
                    .size(28.0)
                    .color(Color32::from_rgb(189, 148, 255)),
            );
            ui.add_space(10.0);
            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 70.0)
                .show(ui, |ui| {
                    egui::Frame::group(ui.style())
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(76, 29, 149)))
                        .show(ui, |ui| {
                            ui.set_min_width(560.0);
                            ui.heading("DISPLAY");
                            egui::ComboBox::from_label("Graphics API")
                                .selected_text(match config.graphics_api {
                                    GraphicsApi::Auto => "Auto · DX12 → Vulkan → OpenGL",
                                    GraphicsApi::DirectX12 => "DirectX 12",
                                    GraphicsApi::Vulkan => "Vulkan",
                                    GraphicsApi::OpenGL | GraphicsApi::DirectX11Fallback => {
                                        "OpenGL"
                                    }
                                })
                                .show_ui(ui, |ui| {
                                    for (api, label) in [
                                        (GraphicsApi::Auto, "Auto · DX12 → Vulkan → OpenGL"),
                                        (GraphicsApi::DirectX12, "DirectX 12"),
                                        (GraphicsApi::Vulkan, "Vulkan"),
                                        (GraphicsApi::OpenGL, "OpenGL"),
                                    ] {
                                        if ui
                                            .selectable_value(&mut config.graphics_api, api, label)
                                            .changed()
                                        {
                                            state.pending_action =
                                                Some(UiAction::SetGraphicsApi(api));
                                        }
                                    }
                                });
                            ui.label("Graphics API changes take effect after restart.");

                            egui::ComboBox::from_label("Display mode")
                                .selected_text(config.display_mode.name())
                                .show_ui(ui, |ui| {
                                    for mode in DisplayMode::ALL {
                                        ui.selectable_value(
                                            &mut config.display_mode,
                                            mode,
                                            mode.name(),
                                        );
                                    }
                                });
                            egui::ComboBox::from_label("Resolution")
                                .selected_text(config.resolution.label())
                                .show_ui(ui, |ui| {
                                    for resolution in Resolution::ALL {
                                        ui.selectable_value(
                                            &mut config.resolution,
                                            resolution,
                                            resolution.label(),
                                        );
                                    }
                                });
                            egui::ComboBox::from_label("FPS cap")
                                .selected_text(config.fps_cap.name())
                                .show_ui(ui, |ui| {
                                    for cap in FpsCap::ALL {
                                        ui.selectable_value(&mut config.fps_cap, cap, cap.name());
                                    }
                                });
                            if ui
                                .button(format!(
                                    "VSync: {}",
                                    if config.vsync { "On" } else { "Off" }
                                ))
                                .clicked()
                            {
                                state.pending_action = Some(UiAction::ToggleVsync);
                            }

                            ui.separator();
                            ui.heading("RENDERING");
                            ui.add(
                                egui::Slider::new(&mut config.render_scale, 0.5..=1.0)
                                    .text("Render scale")
                                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
                            );
                            ui.add(
                                egui::Slider::new(&mut config.bloom_intensity, 0.0..=1.5)
                                    .text("Bloom intensity")
                                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
                            );
                            ui.add(
                                egui::Slider::new(&mut config.atmosphere_intensity, 0.0..=0.8)
                                    .text("Atmosphere")
                                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
                            );
                            ui.add(
                                egui::Slider::new(&mut config.star_density, 0.0..=1.0)
                                    .text("Star density")
                                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
                            );
                            egui::ComboBox::from_label("Upscaling")
                                .selected_text(format!("{:?}", config.upscaling_mode))
                                .show_ui(ui, |ui| {
                                    for mode in [
                                        crate::render::dlss_bridge::UpscalingMode::Native,
                                        crate::render::dlss_bridge::UpscalingMode::DlssQuality,
                                        crate::render::dlss_bridge::UpscalingMode::DlssBalanced,
                                        crate::render::dlss_bridge::UpscalingMode::DlssPerformance,
                                        crate::render::dlss_bridge::UpscalingMode::Spatial,
                                    ] {
                                        ui.selectable_value(
                                            &mut config.upscaling_mode,
                                            mode,
                                            format!("{mode:?}"),
                                        );
                                    }
                                });
                            let dlss = crate::render::dlss_bridge::capabilities();
                            ui.label(format!(
                                "Effective mode: {:?} · DLSS {}",
                                crate::render::dlss_bridge::resolve_mode(config.upscaling_mode),
                                if dlss.available {
                                    "available"
                                } else {
                                    "unavailable; native/spatial fallback active"
                                }
                            ));
                            ui.add_enabled(
                                dlss.frame_generation,
                                egui::Checkbox::new(
                                    &mut config.frame_generation,
                                    "Frame generation",
                                ),
                            );
                            ui.add_enabled(
                                dlss.reflex,
                                egui::Checkbox::new(
                                    &mut config.reflex_low_latency,
                                    "Reflex low latency",
                                ),
                            );

                            ui.separator();
                            ui.heading("ACCESSIBILITY & INTERFACE");
                            egui::ComboBox::from_label("Theme")
                                .selected_text(config.theme.name())
                                .show_ui(ui, |ui| {
                                    for theme in Theme::ALL {
                                        ui.selectable_value(&mut config.theme, theme, theme.name());
                                    }
                                });
                            egui::ComboBox::from_label("Colorblind mode")
                                .selected_text(config.colorblind_mode.name())
                                .show_ui(ui, |ui| {
                                    for mode in ColorblindMode::ALL {
                                        ui.selectable_value(
                                            &mut config.colorblind_mode,
                                            mode,
                                            mode.name(),
                                        );
                                    }
                                });
                            ui.add(
                                egui::Slider::new(&mut config.ui_scale, 0.75..=1.5)
                                    .text("UI scale")
                                    .custom_formatter(|value, _| format!("{:.0}%", value * 100.0)),
                            );
                            ui.checkbox(&mut config.reduce_motion, "Reduce motion");
                            ui.checkbox(
                                &mut config.pause_on_focus_loss,
                                "Pause simulation when window loses focus",
                            );
                            ui.checkbox(
                                &mut config.training_hud_pinned,
                                "Pin training timer widget",
                            );

                            ui.separator();
                            ui.heading("AUDIO");
                            ui.add(
                                egui::Slider::new(&mut config.master_volume, 0.0..=1.0)
                                    .text("Master volume"),
                            );
                            ui.add(
                                egui::Slider::new(&mut config.sfx_volume, 0.0..=1.0)
                                    .text("SFX volume"),
                            );
                            ui.add(
                                egui::Slider::new(&mut config.ambient_volume, 0.0..=1.0)
                                    .text("Ambient hum"),
                            );
                            section7::draw_settings_section7(ui, state, simulation, config);
                            section8::draw_branding_editor(ui, state, simulation);
                            ui.horizontal(|ui| {
                                if ui.button("SAVE EMPIRE").clicked() {
                                    state.pending_action = Some(UiAction::Save);
                                }
                                if ui.button("LOAD EMPIRE").clicked() {
                                    state.pending_action = Some(UiAction::Load);
                                }
                            });
                        });
                });
            if let Some(message) = state.notification.as_deref() {
                ui.label(RichText::new(message).color(Color32::LIGHT_RED));
            }
            if ui.button("BACK  [ESC]").clicked() {
                state.pending_action = Some(UiAction::CloseSettings);
            }
        });
    });
}

fn pill(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::group(ui.style())
        .fill(Color32::from_rgba_unmultiplied(15, 18, 27, 242))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(36, 42, 57)))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, add_contents);
}

fn icon_button(ui: &mut egui::Ui, icon: UiIcon, tooltip: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
    if response.hovered() || response.clicked() {
        ui.painter()
            .rect_filled(rect, 5.0, Color32::from_rgba_unmultiplied(124, 58, 237, 65));
    }
    let color = if response.hovered() {
        Color32::WHITE
    } else {
        Color32::from_rgb(180, 190, 205)
    };
    paint_vector_icon(ui.painter(), rect.center(), icon, color, 15.0);
    response.on_hover_text(tooltip)
}

fn nav_icon_button(
    ui: &mut egui::Ui,
    icon: UiIcon,
    title: &str,
    selected: bool,
    collapsed: bool,
) -> egui::Response {
    let width = if collapsed { 30.0 } else { 132.0 };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 27.0), Sense::click());
    if selected || response.hovered() {
        let fill = if selected {
            Color32::from_rgba_unmultiplied(124, 58, 237, 58)
        } else {
            Color32::from_rgba_unmultiplied(255, 255, 255, 16)
        };
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    let color = if selected {
        Color32::from_rgb(196, 181, 253)
    } else if response.hovered() {
        Color32::WHITE
    } else {
        Color32::from_rgb(165, 176, 193)
    };
    let icon_center = Pos2::new(rect.left() + 14.0, rect.center().y);
    paint_vector_icon(ui.painter(), icon_center, icon, color, 15.0);
    if !collapsed {
        ui.painter().text(
            Pos2::new(rect.left() + 28.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            title,
            egui::FontId::proportional(12.0),
            color,
        );
    }
    response.on_hover_text(title)
}

fn brand_icon(emblem: &str) -> UiIcon {
    match emblem {
        "⚡" | "✦" => UiIcon::Tech,
        "❖" => UiIcon::Consortium,
        "♛" => UiIcon::Leaders,
        "◉" => UiIcon::Updates,
        _ => UiIcon::Brand,
    }
}

pub(super) fn icon_choice(
    ui: &mut egui::Ui,
    icon: UiIcon,
    selected: bool,
    color: Color32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            4.0,
            Color32::from_rgba_unmultiplied(124, 58, 237, if selected { 72 } else { 32 }),
        );
    }
    paint_vector_icon(
        ui.painter(),
        rect.center(),
        icon,
        if response.hovered() {
            Color32::WHITE
        } else {
            color
        },
        16.0,
    );
    response
}

pub(super) fn brand_mark(ui: &mut egui::Ui, emblem: &str, rgb: [u8; 3]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    paint_vector_icon(
        ui.painter(),
        rect.center(),
        brand_icon(emblem),
        Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
        16.0,
    );
}

fn paint_vector_icon(
    painter: &egui::Painter,
    center: Pos2,
    icon: UiIcon,
    color: Color32,
    size: f32,
) {
    let stroke = Stroke::new((size / 9.0).max(1.2), color);
    let point = |x: f32, y: f32| center + Vec2::new(x * size, y * size);
    let line = |a: (f32, f32), b: (f32, f32)| {
        painter.line_segment([point(a.0, a.1), point(b.0, b.1)], stroke);
    };
    let polyline = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|(x, y)| point(*x, *y)).collect(),
            stroke,
        ));
    };
    match icon {
        UiIcon::Infrastructure => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center, Vec2::new(size * 0.78, size * 0.92)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            for y in [-0.2, 0.1, 0.4] {
                line((-0.26, y), (0.26, y));
                painter.circle_filled(point(0.22, y), size * 0.035, color);
            }
        }
        UiIcon::Models => {
            line((-0.25, -0.23), (0.23, -0.23));
            line((-0.25, -0.23), (0.0, 0.24));
            line((0.23, -0.23), (0.0, 0.24));
            for (x, y) in [(-0.25, -0.23), (0.23, -0.23), (0.0, 0.24)] {
                painter.circle_filled(point(x, y), size * 0.11, color);
            }
        }
        UiIcon::Tech => {
            for (a, b) in [
                ((0.0, -0.48), (0.0, -0.26)),
                ((0.0, 0.26), (0.0, 0.48)),
                ((-0.48, 0.0), (-0.26, 0.0)),
                ((0.26, 0.0), (0.48, 0.0)),
                ((-0.34, -0.34), (-0.18, -0.18)),
                ((0.18, 0.18), (0.34, 0.34)),
                ((0.34, -0.34), (0.18, -0.18)),
                ((-0.18, 0.18), (-0.34, 0.34)),
            ] {
                line(a, b);
            }
            painter.circle_stroke(center, size * 0.2, stroke);
        }
        UiIcon::Market => {
            line((-0.42, 0.4), (0.42, 0.4));
            for (x, height) in [(-0.27, 0.35), (0.0, 0.62), (0.27, 0.46)] {
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        point(x - 0.075, 0.34 - height),
                        point(x + 0.075, 0.34),
                    ),
                    1.0,
                    color,
                );
            }
        }
        UiIcon::Contracts => {
            painter.rect_stroke(
                egui::Rect::from_center_size(center, Vec2::new(size * 0.68, size * 0.9)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            for y in [-0.22, 0.0, 0.22] {
                line((-0.2, y), (0.2, y));
            }
        }
        UiIcon::Consortium => {
            for (a, b) in [
                ((-0.28, -0.18), (0.28, -0.18)),
                ((-0.28, -0.18), (0.0, 0.3)),
                ((0.28, -0.18), (0.0, 0.3)),
            ] {
                line(a, b);
            }
            for (x, y) in [(-0.28, -0.18), (0.28, -0.18), (0.0, 0.3)] {
                painter.circle_filled(point(x, y), size * 0.11, color);
            }
        }
        UiIcon::Staff => {
            painter.circle_stroke(point(0.0, -0.2), size * 0.16, stroke);
            polyline(&[
                (-0.38, 0.4),
                (-0.34, 0.2),
                (-0.2, 0.06),
                (0.0, 0.0),
                (0.2, 0.06),
                (0.34, 0.2),
                (0.38, 0.4),
            ]);
        }
        UiIcon::Auction => {
            line((-0.31, -0.34), (0.16, 0.12));
            line((-0.14, -0.45), (0.27, -0.05));
            line((-0.39, -0.22), (-0.2, -0.42));
            line((0.1, 0.18), (0.28, 0.0));
            line((0.19, 0.25), (0.42, 0.25));
            line((0.28, 0.16), (0.28, 0.4));
        }
        UiIcon::Leaders => {
            polyline(&[
                (-0.4, -0.22),
                (-0.28, 0.28),
                (-0.08, 0.06),
                (0.0, 0.3),
                (0.12, 0.06),
                (0.31, 0.28),
                (0.4, -0.22),
                (-0.4, -0.22),
            ]);
            line((-0.32, 0.4), (0.32, 0.4));
        }
        UiIcon::Updates => {
            painter.circle_stroke(center, size * 0.4, stroke);
            line((0.0, 0.0), (0.0, -0.24));
            line((0.0, 0.0), (0.2, 0.1));
        }
        UiIcon::Analytics => {
            line((-0.4, -0.35), (-0.4, 0.38));
            line((-0.4, 0.38), (0.42, 0.38));
            polyline(&[(-0.3, 0.18), (-0.08, -0.04), (0.1, 0.08), (0.34, -0.28)]);
        }
        UiIcon::Badges => {
            painter.circle_stroke(point(0.0, -0.12), size * 0.28, stroke);
            polyline(&[
                (-0.2, 0.12),
                (-0.28, 0.42),
                (0.0, 0.28),
                (0.28, 0.42),
                (0.2, 0.12),
            ]);
        }
        UiIcon::Shop => {
            painter.rect_stroke(
                egui::Rect::from_min_max(point(-0.34, -0.12), point(0.34, 0.4)),
                2.0,
                stroke,
                egui::StrokeKind::Middle,
            );
            polyline(&[
                (-0.2, -0.12),
                (-0.18, -0.3),
                (0.0, -0.42),
                (0.18, -0.3),
                (0.2, -0.12),
            ]);
        }
        UiIcon::Pause => {
            painter.rect_filled(
                egui::Rect::from_min_max(point(-0.32, -0.38), point(-0.08, 0.38)),
                1.0,
                color,
            );
            painter.rect_filled(
                egui::Rect::from_min_max(point(0.08, -0.38), point(0.32, 0.38)),
                1.0,
                color,
            );
        }
        UiIcon::Play => {
            painter.add(egui::Shape::convex_polygon(
                vec![point(-0.26, -0.42), point(0.38, 0.0), point(-0.26, 0.42)],
                color,
                Stroke::NONE,
            ));
        }
        UiIcon::Volume | UiIcon::Muted => {
            painter.rect_filled(
                egui::Rect::from_min_max(point(-0.42, -0.14), point(-0.2, 0.14)),
                1.0,
                color,
            );
            polyline(&[(-0.2, -0.14), (0.1, -0.36), (0.1, 0.36), (-0.2, 0.14)]);
            if matches!(icon, UiIcon::Muted) {
                line((0.2, -0.2), (0.44, 0.2));
                line((0.44, -0.2), (0.2, 0.2));
            } else {
                for (radius, start, end) in [(0.25, -0.28, 0.28), (0.4, -0.42, 0.42)] {
                    let points: Vec<Pos2> = (0..=8)
                        .map(|i| {
                            let angle = start + (end - start) * i as f32 / 8.0;
                            point(0.02 + angle.sin() * radius, angle.cos() * radius)
                        })
                        .collect();
                    painter.add(egui::Shape::line(points, stroke));
                }
            }
        }
        UiIcon::Settings => {
            painter.circle_stroke(center, size * 0.25, stroke);
            painter.circle_filled(center, size * 0.08, color);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::TAU / 8.0;
                let (sin, cos) = angle.sin_cos();
                line((sin * 0.34, cos * 0.34), (sin * 0.47, cos * 0.47));
            }
        }
        UiIcon::Help => {
            painter.circle_stroke(center, size * 0.4, stroke);
            polyline(&[
                (-0.14, -0.12),
                (-0.12, -0.28),
                (0.02, -0.36),
                (0.19, -0.28),
                (0.2, -0.12),
                (0.0, 0.04),
                (0.0, 0.16),
            ]);
            painter.circle_filled(point(0.0, 0.31), size * 0.045, color);
        }
        UiIcon::Home => {
            polyline(&[(-0.42, -0.04), (0.0, -0.42), (0.42, -0.04)]);
            line((-0.31, -0.12), (-0.31, 0.38));
            line((0.31, -0.12), (0.31, 0.38));
            line((-0.31, 0.38), (0.31, 0.38));
            line((-0.08, 0.38), (-0.08, 0.1));
            line((0.08, 0.38), (0.08, 0.1));
        }
        UiIcon::Menu => {
            for y in [-0.28, 0.0, 0.28] {
                line((-0.4, y), (0.4, y));
            }
        }
        UiIcon::ChevronLeft => {
            polyline(&[(0.14, -0.38), (-0.18, 0.0), (0.14, 0.38)]);
        }
        UiIcon::ChevronRight => {
            polyline(&[(-0.14, -0.38), (0.18, 0.0), (-0.14, 0.38)]);
        }
        UiIcon::Brand => {
            polyline(&[
                (-0.34, -0.2),
                (0.0, -0.42),
                (0.34, -0.2),
                (0.34, 0.2),
                (0.0, 0.42),
                (-0.34, 0.2),
                (-0.34, -0.2),
            ]);
            painter.circle_filled(center, size * 0.09, color);
        }
    }
}

fn stat_pill(ui: &mut egui::Ui, title: &str, value: &str, color: Color32) {
    pill(ui, |ui| {
        ui.vertical(|ui| {
            ui.label(RichText::new(title).size(9.0).color(Color32::GRAY));
            ui.label(RichText::new(value).strong().color(color));
        });
    });
}

fn menu_button(ui: &mut egui::Ui, label: &str) -> bool {
    ui.add_sized(
        [270.0, 48.0],
        egui::Button::new(RichText::new(label).strong())
            .fill(Color32::from_rgb(20, 19, 28))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(124, 58, 237))),
    )
    .clicked()
}

fn format_time(seconds: f32) -> String {
    let seconds = seconds.max(0.0) as u64;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds / 60) % 60,
        seconds % 60
    )
}

pub(super) fn format_currency(value: f64) -> String {
    format!("${}", format_compact_number(value))
}

fn format_compact_count(value: f64) -> String {
    if !value.is_finite() {
        return "N/A".to_owned();
    }
    let absolute = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };
    if absolute >= 1_000_000.0 {
        format!("{sign}{:.1}M", absolute / 1_000_000.0)
    } else if absolute >= 1_000.0 {
        format!("{sign}{:.1}K", absolute / 1_000.0)
    } else {
        format!("{sign}{}", grouped_integer(absolute))
    }
}

fn format_compact_number(value: f64) -> String {
    if !value.is_finite() {
        return "N/A".to_owned();
    }
    let absolute = value.abs();
    let sign = if value < 0.0 { "-" } else { "" };
    if absolute >= 1_000_000_000.0 {
        format!("{sign}{:.2}B", absolute / 1_000_000_000.0)
    } else if absolute >= 1_000_000.0 {
        format!("{sign}{:.2}M", absolute / 1_000_000.0)
    } else {
        format!("{sign}{}", grouped_integer(absolute))
    }
}

fn grouped_integer(value: f64) -> String {
    let digits = format!("{value:.0}");
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn tutorial_overlay_visible(state: &UiState) -> bool {
    state.tutorial_step.is_some() && state.offline_summary.is_none()
}

fn uptime_percent(simulation: &Simulation) -> f32 {
    let total = simulation
        .nodes
        .iter()
        .filter(|node| node.owned && node.racks > 0)
        .count();
    if total == 0 {
        0.0
    } else {
        simulation
            .nodes
            .iter()
            .filter(|node| node.owned && node.racks > 0 && node.operational)
            .count() as f32
            / total as f32
            * 100.0
    }
}

fn overlay_name(mode: MapOverlay) -> &'static str {
    match mode {
        MapOverlay::Overview => "Overview",
        MapOverlay::ThermalPower => "Thermal / Power",
        MapOverlay::FiberLatency => "Fiber Latency",
        MapOverlay::DemandHeatmap => "Demand Density",
        MapOverlay::PowerGrid => "Power Grid",
        MapOverlay::MarketShare => "Market Share",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        clamp_build_menu_position, find_badge_position, format_compact_count,
        format_compact_number, model_status_label, toggle_model_capability,
        tutorial_overlay_visible, UiState,
    };
    use crate::ai_runtime::{AiDevice, AiStatus};
    use crate::sim::{economy_events::OfflineSummary, ModelCapability, RegionId};
    use egui::{Pos2, Vec2};

    #[test]
    fn main_menu_ai_status_distinguishes_live_gpu_loading_and_offline_fallback() {
        let (live, _) = model_status_label("ADVISOR", &AiStatus::Live(AiDevice::GpuVulkan));
        let (loading, _) =
            model_status_label("RIVALS", &AiStatus::Starting("Loading model.".to_owned()));
        let (offline, _) = model_status_label(
            "RIVALS",
            &AiStatus::Offline("Model file missing.".to_owned()),
        );

        assert_eq!(live, "ADVISOR: LIVE · GPU/Vulkan");
        assert_eq!(loading, "RIVALS: LOADING");
        assert_eq!(offline, "RIVALS: OFFLINE · rules fallback");
    }

    #[test]
    fn floating_world_popups_expire_after_three_seconds() {
        let mut state = UiState::default();
        state.show_world_popup(
            RegionId::TokyoHq,
            "FACILITY ONLINE".to_owned(),
            [74, 222, 128],
        );

        state.advance_world_popups(2.9);
        assert_eq!(state.world_popups.len(), 1);
        state.advance_world_popups(0.1);
        assert!(state.world_popups.is_empty());
    }

    #[test]
    fn build_site_menu_position_stays_inside_normal_window_bounds() {
        let screen = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0));
        let position = clamp_build_menu_position(Pos2::new(1270.0, 710.0), screen);

        assert!(position.x >= screen.left());
        assert!(position.y >= screen.top());
        assert!(position.x + 280.0 <= screen.right());
        assert!(position.y + 170.0 <= screen.bottom());
    }

    #[test]
    fn model_capability_chips_keep_one_selected_and_allow_multiple() {
        let mut capabilities = vec![ModelCapability::Text];
        toggle_model_capability(&mut capabilities, ModelCapability::Text);
        assert_eq!(capabilities, vec![ModelCapability::Text]);

        toggle_model_capability(&mut capabilities, ModelCapability::Vision);
        assert_eq!(
            capabilities,
            vec![ModelCapability::Text, ModelCapability::Vision]
        );
        toggle_model_capability(&mut capabilities, ModelCapability::Text);
        assert_eq!(capabilities, vec![ModelCapability::Vision]);
    }

    #[test]
    fn hud_numbers_use_grouping_and_compact_suffixes() {
        assert_eq!(format_compact_number(9_528.0), "9,528");
        assert_eq!(format_compact_number(1_240_000.0), "1.24M");
        assert_eq!(format_compact_number(4_800_000_000.0), "4.80B");
        assert_eq!(format_compact_count(124_300_000.0), "124.3M");
    }

    #[test]
    fn offline_progress_defers_the_tutorial_until_claimed() {
        let mut state = UiState {
            tutorial_step: Some(0),
            offline_summary: Some(OfflineSummary::default()),
            ..UiState::default()
        };
        assert!(!tutorial_overlay_visible(&state));
        state.offline_summary = None;
        assert!(tutorial_overlay_visible(&state));
    }

    #[test]
    fn map_badges_choose_non_overlapping_positions_when_space_allows() {
        let bounds = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 200.0));
        let size = Vec2::new(90.0, 40.0);
        let first = find_badge_position(Pos2::new(150.0, 100.0), size, &[], bounds)
            .expect("first badge fits");
        let second = find_badge_position(Pos2::new(153.0, 101.0), size, &[first], bounds)
            .expect("second badge can be nudged");
        assert!(!first.intersects(second));
    }

    #[test]
    fn notification_toasts_are_capped_and_expire() {
        let mut state = UiState::default();
        for index in 0..5 {
            state.add_toast(format!("Notice {index}"));
        }
        assert_eq!(state.toasts.len(), 4);
        state.advance_toasts(5.0);
        assert!(state.toasts.is_empty());
    }

    #[test]
    fn command_palette_can_be_toggled_and_closed_without_opening_settings() {
        let mut state = UiState::default();
        state.command_query = "Tokyo".to_owned();
        state.toggle_command_palette();
        assert!(state.command_palette_open);
        assert!(state.command_query.is_empty());
        assert!(state.close_command_palette());
        assert!(!state.command_palette_open);
        assert_eq!(state.screen, super::GameScreen::MainMenu);
    }
}
