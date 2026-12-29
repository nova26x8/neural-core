mod ai_runtime;
mod audio;
mod config;
mod geo;
mod logger;
mod render;
mod sim;
mod ui;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use ai_runtime::{AiResponse, AiRuntime, AiStatus};
use anyhow::{Context, Result};
use config::{DisplayMode, GameConfig};
use egui_winit::State as EguiWinitState;
use render::{dlss_bridge::effective_render_scale, RenderBackend, WgpuRenderer};
use sim::{economy_events::BalancePack, BuildingKind, RegionId, Simulation, SimulationEvent};
use ui::{GameScreen, UiAction, UiState};
use winit::{
    application::ApplicationHandler,
    event::{ElementState, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, PhysicalKey},
    window::{Fullscreen, Window, WindowAttributes, WindowId},
};

const FIXED_STEP: Duration = Duration::from_nanos(1_000_000_000 / 60);
const MAX_FRAME_DELTA: Duration = Duration::from_millis(50);

fn main() {
    logger::init_logger();
    if let Err(error) = run() {
        logger::log_error(&format!("NEURAL CORE could not start: {error:#}"));
        eprintln!("NEURAL CORE could not start: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    match std::env::current_exe() {
        Ok(path) => logger::log_info(&format!("Executable path: {}", path.display())),
        Err(error) => logger::log_error(&format!("Could not determine executable path: {error}")),
    }
    match std::env::current_dir() {
        Ok(path) => logger::log_info(&format!("Process working directory: {}", path.display())),
        Err(error) => logger::log_error(&format!("Could not determine working directory: {error}")),
    }
    let data_dir = config::app_data_dir()?;
    logger::log_info(&format!(
        "Application data directory: {}",
        data_dir.display()
    ));
    let smoke_test = std::env::args().any(|argument| argument == "--smoke-test");
    let mut config = GameConfig::load()?;
    if smoke_test {
        config.graphics_api = config::GraphicsApi::DirectX12;
        config.vsync = false;
        config.fps_cap = config::FpsCap::Fps60;
        config.reduce_motion = true;
    }
    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = GameApp::new(config);
    app.smoke_test_frames_remaining = if smoke_test { 6 } else { 0 };
    app.smoke_test_started_at = smoke_test.then(Instant::now);
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.startup_error.take() {
        anyhow::bail!(error);
    }
    if smoke_test && app.smoke_test_frames_remaining != 0 {
        anyhow::bail!(
            "Graphics smoke test exited with {} frames remaining",
            app.smoke_test_frames_remaining
        );
    }
    Ok(())
}

struct GameApp {
    config: GameConfig,
    ai_runtime: AiRuntime,
    window: Option<Arc<Window>>,
    renderer: Option<WgpuRenderer>,
    egui_context: egui::Context,
    egui_state: Option<EguiWinitState>,
    ui_state: UiState,
    simulation: Simulation,
    audio: audio::AudioSystem,
    last_frame: Instant,
    accumulator: Duration,
    fps_sample_start: Instant,
    frames_in_sample: u32,
    fps: f32,
    last_render_time: Duration,
    last_autosave: Instant,
    notification_until: Option<Instant>,
    config_save_deadline: Option<Instant>,
    startup_error: Option<String>,
    last_hovered_node: Option<RegionId>,
    focus_paused_speed: Option<f32>,
    smoke_test_frames_remaining: u8,
    smoke_test_started_at: Option<Instant>,
    first_frame_logged: bool,
    advisor_request_started: Option<Instant>,
    advisor_fallback: Option<String>,
}

impl GameApp {
    fn new(config: GameConfig) -> Self {
        let ai_runtime = AiRuntime::new(config.ai.clone());
        let (mut simulation, offline_summary) = Simulation::load_slot(config.active_save_slot)
            .unwrap_or_else(|error| {
                logger::log_error(&format!(
                    "Could not load save slot {}; starting a new empire: {error:#}",
                    config.active_save_slot
                ));
                (Simulation::new(), None)
            });
        if let Some(mod_file) = config.active_mod_pack.as_deref() {
            if let Ok(pack) = BalancePack::load_file(mod_file) {
                simulation.set_balance_pack(pack);
            }
        }
        let streak_reward = simulation.check_daily_streak();
        let mut ui_state = UiState::default();
        ui_state.offline_summary = offline_summary;
        if !config.tutorial_completed {
            ui_state.tutorial_step = Some(0);
        }
        ui_state.advisor_status =
            AiStatus::Starting("Trying GPU/Vulkan first; CPU/RAM fallback is enabled.".to_owned());
        if let Some((days, bonus)) = streak_reward {
            ui_state.notification = Some(format!(
                "Daily Streak Day {days}! +${bonus:.0} login bonus claimed."
            ));
        }
        Self {
            config,
            ai_runtime,
            window: None,
            renderer: None,
            egui_context: egui::Context::default(),
            egui_state: None,
            ui_state,
            simulation,
            audio: audio::AudioSystem::default(),
            last_frame: Instant::now(),
            accumulator: Duration::ZERO,
            fps_sample_start: Instant::now(),
            frames_in_sample: 0,
            fps: 0.0,
            last_render_time: Duration::ZERO,
            last_autosave: Instant::now(),
            notification_until: None,
            config_save_deadline: None,
            startup_error: None,
            last_hovered_node: None,
            focus_paused_speed: None,
            smoke_test_frames_remaining: 0,
            smoke_test_started_at: None,
            first_frame_logged: false,
            advisor_request_started: None,
            advisor_fallback: None,
        }
    }

    fn create_window(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let window = Arc::new(
            event_loop
                .create_window(
                    WindowAttributes::default()
                        .with_title("NEURAL CORE")
                        .with_inner_size(winit::dpi::LogicalSize::new(
                            self.config.resolution.dimensions().0 as f64,
                            self.config.resolution.dimensions().1 as f64,
                        ))
                        .with_min_inner_size(winit::dpi::LogicalSize::new(900.0, 600.0)),
                )
                .context("Could not create the game window")?,
        );
        Self::apply_window_settings(window.as_ref(), &self.config);
        let (mut renderer, actual_api) = pollster::block_on(WgpuRenderer::new(
            Arc::clone(&window),
            self.config.graphics_api,
            self.config.vsync,
        ))?;
        renderer.set_render_scale(effective_render_scale(
            self.config.upscaling_mode,
            self.config.render_scale,
        ));
        renderer.set_globe_visuals(
            self.config.bloom_intensity,
            self.config.atmosphere_intensity,
            self.config.star_density,
            self.config.reduce_motion,
        );
        eprintln!("Renderer initialized using {actual_api:?}");
        logger::log_info(&format!("Chosen wgpu backend: {actual_api:?}"));
        self.egui_state = Some(EguiWinitState::new(
            self.egui_context.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        ));
        self.renderer = Some(renderer);
        window.request_redraw();
        self.window = Some(window);
        Ok(())
    }

    fn draw_frame(&mut self, event_loop: &ActiveEventLoop) {
        let Some(window) = self.window.as_ref().map(Arc::clone) else {
            return;
        };
        if self.renderer.is_none() {
            return;
        }
        if self.egui_state.is_none() {
            return;
        }

        let now = Instant::now();
        let frame_delta = now.saturating_duration_since(self.last_frame);
        self.last_frame = now;
        self.ui_state
            .advance_world_popups(frame_delta.as_secs_f32());
        self.ui_state.advance_toasts(frame_delta.as_secs_f32());
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_auto_rotate(self.ui_state.screen == GameScreen::MainMenu);
            renderer.advance_camera(frame_delta.min(MAX_FRAME_DELTA).as_secs_f32());
        }
        self.accumulator += frame_delta.min(MAX_FRAME_DELTA);
        while self.accumulator >= FIXED_STEP {
            if self.ui_state.screen == GameScreen::Playing && self.ui_state.sim_speed > 0.0 {
                let events = self
                    .simulation
                    .tick(FIXED_STEP.as_secs_f32() * self.ui_state.sim_speed);
                self.handle_simulation_events(events);
            }
            self.accumulator -= FIXED_STEP;
        }
        if self
            .notification_until
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.ui_state.notification = None;
            self.notification_until = None;
        }
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.set_world(&self.simulation, self.ui_state.map_overlay);
        }

        let input = self
            .egui_state
            .as_mut()
            .expect("egui state initialized with the window")
            .take_egui_input(window.as_ref());
        let size = window.inner_size();
        let viewport = [size.width, size.height];
        let hovered_node = self
            .renderer
            .as_ref()
            .and_then(|renderer| renderer.hovered_node(viewport));
        if hovered_node != self.last_hovered_node {
            if hovered_node.is_some() {
                self.audio.play(audio::SoundCue::UiHover);
            }
            self.last_hovered_node = hovered_node;
        }
        let map_labels = self
            .renderer
            .as_ref()
            .map(|renderer| renderer.node_labels(viewport))
            .unwrap_or_default();
        let renderer_info = self
            .renderer
            .as_ref()
            .expect("renderer initialized with the window")
            .info();
        while let Some(response) = self.ai_runtime.try_recv() {
            match response {
                AiResponse::Advisor { text, status } => {
                    self.ui_state.advisor_message = Some(text);
                    self.ui_state.advisor_status = status.clone();
                    self.ui_state.advisor_loading = false;
                    self.advisor_request_started = None;
                    self.advisor_fallback = None;
                    self.notify("Operations Advisor response ready.");
                }
                AiResponse::RivalQuote { rival_index, text } => {
                    self.ui_state.rival_quotes.insert(rival_index, text);
                    self.notify("Rival transmission received.");
                }
                AiResponse::ModelStatus { role, status } => {
                    logger::log_info(&format!(
                        "AI model status updated: role={role:?}, status={status:?}."
                    ));
                    match role {
                        ai_runtime::AiModelRole::Advisor => {
                            self.ui_state.advisor_status = status;
                        }
                        ai_runtime::AiModelRole::Rivals => {
                            self.ui_state.rivals_status = status;
                        }
                    }
                }
            }
        }
        if self
            .advisor_request_started
            .is_some_and(|started| started.elapsed() >= Duration::from_secs(6))
        {
            self.advisor_request_started = None;
            self.ui_state.advisor_loading = false;
            let reason = "Advisor request timed out; offline guidance is shown.".to_owned();
            self.ui_state.advisor_status = AiStatus::Offline(reason.clone());
            if let Some(fallback) = self.advisor_fallback.take() {
                self.ui_state.advisor_message = Some(fallback);
            }
            self.notify(reason);
        }
        self.ui_state.placement_preview = if self.ui_state.data_center_placement_mode {
            Some(
                match self
                    .renderer
                    .as_ref()
                    .and_then(|renderer| renderer.cursor_location(viewport))
                {
                    Some((latitude, longitude)) => {
                        match self
                            .simulation
                            .validate_data_center_position(latitude, longitude)
                        {
                            Ok(()) => (true, "Clear land site — click to build".to_owned()),
                            Err(error) => (false, error.to_string()),
                        }
                    }
                    None => (
                        false,
                        "Move the cursor over the visible globe surface.".to_owned(),
                    ),
                },
            )
        } else {
            None
        };
        let old_config = self.config.clone();
        let frame_screen = self.ui_state.screen;
        let output = self.egui_context.run(input, |context| {
            ui::draw(
                context,
                &mut self.ui_state,
                &self.simulation,
                &mut self.config,
                &renderer_info,
                hovered_node,
                &map_labels,
                self.fps,
                self.last_render_time.as_secs_f32() * 1000.0,
            )
        });
        if self.smoke_test_frames_remaining == 6 {
            let menu_visible = self.ui_state.screen == GameScreen::MainMenu
                && !self.ui_state.advisor_open
                && !output.shapes.is_empty();
            logger::log_info(&format!(
                "Smoke-test Main Menu UI frame: AI model status and Advisor entry rendered; egui_shapes={}.",
                output.shapes.len()
            ));
            if !menu_visible {
                self.startup_error = Some(
                    "Graphics smoke test failed: expected the Main Menu and AI entry to be drawn."
                        .to_owned(),
                );
                event_loop.exit();
                return;
            }
            self.ui_state.screen = GameScreen::Playing;
            self.ui_state.advisor_open = true;
            self.ui_state.data_center_placement_mode = true;
            self.ui_state.build_site_context = Some(ui::BuildSiteContext {
                latitude: 40.71,
                longitude: -74.0,
                position: egui::pos2(480.0, 300.0),
                can_build: true,
                reason: "Smoke-test site ready.".to_owned(),
            });
            logger::log_info(
                "Graphics smoke test switched to Playing with AI Advisor, placement mode, and the site context menu active.",
            );
        } else if self.smoke_test_frames_remaining == 5 {
            let controls_visible = self.ui_state.screen == GameScreen::Playing
                && self.ui_state.advisor_open
                && self.ui_state.data_center_placement_mode
                && self.ui_state.build_site_context.is_some();
            logger::log_info(&format!(
                "Smoke-test UI frame: Build Data Center HUD, AI Advisor, and globe site context menu enabled; egui_shapes={}.",
                output.shapes.len()
            ));
            if !controls_visible || output.shapes.is_empty() {
                self.startup_error = Some(
                    "Graphics smoke test failed: expected game HUD controls and site menu were not drawn.".to_owned(),
                );
                event_loop.exit();
                return;
            }
        }
        if old_config != self.config {
            self.config.normalize_volumes();
            self.config_save_deadline = Some(Instant::now() + Duration::from_millis(600));
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.set_globe_visuals(
                    self.config.bloom_intensity,
                    self.config.atmosphere_intensity,
                    self.config.star_density,
                    self.config.reduce_motion,
                );
            }
            if (old_config.render_scale, old_config.upscaling_mode)
                != (self.config.render_scale, self.config.upscaling_mode)
            {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.set_render_scale(effective_render_scale(
                        self.config.upscaling_mode,
                        self.config.render_scale,
                    ));
                }
            }
            if (old_config.display_mode, old_config.resolution)
                != (self.config.display_mode, self.config.resolution)
            {
                Self::apply_window_settings(window.as_ref(), &self.config);
            }
        }
        self.audio.update(
            self.simulation.total_load(),
            self.simulation.cooling_load(),
            self.config.master_volume,
            self.config.sfx_volume,
            self.config.ambient_volume,
            self.config.alerts_volume,
            self.config.muted,
        );
        if self.ui_state.ui_click_triggered {
            self.ui_state.ui_click_triggered = false;
            self.audio.play(audio::SoundCue::UiClick);
        }
        if self
            .config_save_deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            Self::save_settings(&self.config);
            self.config_save_deadline = None;
        }
        self.egui_state
            .as_mut()
            .expect("egui state initialized with the window")
            .handle_platform_output(window.as_ref(), output.platform_output.clone());

        if let Some(action) = self.ui_state.pending_action.take() {
            match action {
                UiAction::NewGame => {
                    self.simulation = Simulation::new();
                    self.ui_state.screen = GameScreen::Playing;
                    self.notify("New Tokyo network online.");
                    self.last_autosave = Instant::now();
                }
                UiAction::Continue => self.load_empire(),
                UiAction::OpenSettings => self.ui_state.open_settings(),
                UiAction::CloseSettings => {
                    self.flush_pending_settings();
                    self.ui_state.close_settings();
                }
                UiAction::Quit => event_loop.exit(),
                UiAction::ToggleVsync => {
                    self.config.vsync = !self.config.vsync;
                    Self::save_settings(&self.config);
                    if let Some(renderer) = self.renderer.as_mut() {
                        renderer.set_vsync(self.config.vsync);
                    }
                }
                UiAction::SetGraphicsApi(api) => {
                    self.config.graphics_api = api;
                    Self::save_settings(&self.config);
                }
                UiAction::FocusNode(id) => {
                    let size = window.inner_size();
                    if let Some(renderer) = self.renderer.as_mut() {
                        renderer.focus_region(id, [size.width, size.height]);
                    }
                }
                UiAction::ToggleDataCenterPlacement => {
                    if !self.ui_state.data_center_placement_mode
                        && self.simulation.player_data_center_count()
                            >= sim::MAX_DATA_CENTERS_PER_CORP
                    {
                        self.notify("Your corporation has reached the 10 data center limit.");
                    } else {
                        self.ui_state.data_center_placement_mode =
                            !self.ui_state.data_center_placement_mode;
                        self.ui_state.placement_preview = None;
                        logger::log_info(&format!(
                            "Build mode toggled: active={}, data_centers={}/{}",
                            self.ui_state.data_center_placement_mode,
                            self.simulation.player_data_center_count(),
                            sim::MAX_DATA_CENTERS_PER_CORP
                        ));
                        self.notify(if self.ui_state.data_center_placement_mode {
                            "Left-click to build · Right-click the globe for site options · Esc to cancel."
                        } else {
                            "Data center placement cancelled."
                        });
                    }
                }
                UiAction::BuildDataCenterAt(latitude, longitude) => {
                    self.place_data_center(latitude, longitude);
                }
                UiAction::RequestAdvisor(user_question) => {
                    let hottest_temperature = self
                        .simulation
                        .nodes
                        .iter()
                        .filter(|node| node.owned)
                        .map(|node| node.temperature_c)
                        .fold(0.0_f32, f32::max);
                    let fallback = ai_runtime::rule_based_advisor(
                        self.simulation.credits,
                        hottest_temperature,
                        self.simulation.cooling_load(),
                    );
                    let snapshot = serde_json::json!({
                        "credits": self.simulation.credits,
                        "hottest_temperature_c": hottest_temperature,
                        "cooling_load_percent": self.simulation.cooling_load() * 100.0,
                        "data_centers": {
                            "owned": self.simulation.player_data_center_count(),
                            "limit": sim::MAX_DATA_CENTERS_PER_CORP,
                        },
                        "active_regions": self.simulation.active_nodes(),
                        "tokens_per_second": self.simulation.tokens_per_second(),
                        "valuation": self.simulation.valuation(),
                        "frontier_models": self.simulation.model_lab.models.iter()
                            .filter(|model| !model.archived)
                            .take(12)
                            .map(|model| serde_json::json!({
                                "name": model.draft.name,
                                "status": model.status.name(),
                                "capabilities": model.draft.capabilities.iter()
                                    .map(|capability| capability.name())
                                    .collect::<Vec<_>>(),
                                "classification": model.draft.capability_badge(),
                                "synergies": model.draft.synergies().iter()
                                    .map(|synergy| synergy.name())
                                    .collect::<Vec<_>>(),
                                "power_score": model.power_score(),
                            }))
                            .collect::<Vec<_>>(),
                    });
                    let prompt = format!(
                        "You are the operational advisor for a data-center tycoon. Give one practical action in under 45 words. This is a stateless request; use only this question and current JSON snapshot. Question: {user_question}\nSnapshot: {snapshot}"
                    );
                    self.advisor_fallback = Some(fallback.clone());
                    match self.ai_runtime.request_advisor(prompt, fallback.clone()) {
                        Ok(()) => {
                            self.advisor_request_started = Some(Instant::now());
                            self.ui_state.advisor_loading = true;
                            self.notify("Advisor request sent; offline fallback is ready.");
                        }
                        Err(error) => {
                            self.ui_state.advisor_loading = false;
                            self.ui_state.advisor_message = Some(fallback);
                            self.ui_state.advisor_status = AiStatus::Offline(error.to_owned());
                            self.advisor_fallback = None;
                            self.advisor_request_started = None;
                            self.notify(error);
                        }
                    }
                }
                UiAction::RequestRivalQuote(index) => {
                    if let Some(rival) = self.simulation.rivals.get(index) {
                        let fallback =
                            ai_runtime::rival_template_quote(&rival.name, rival.strategy.name());
                        let snapshot = serde_json::json!({
                            "company": {
                                "name": rival.name,
                                "strategy": rival.strategy.name(),
                                "valuation": rival.valuation,
                                "cash": rival.cash,
                                "hub_count": rival.hubs.len(),
                                "model_count": rival.models.len(),
                            },
                            "market": {
                                "player_data_centers": self.simulation.player_data_center_count(),
                                "player_tokens_per_second": self.simulation.tokens_per_second(),
                                "rival_count": self.simulation.rivals.len(),
                            }
                        });
                        let prompt = format!(
                            "Write a brief in-character public quote for this AI competitor. Mention global compute competition. No more than 20 words. This is stateless; use only the current JSON snapshot.\nSnapshot: {snapshot}"
                        );
                        match self.ai_runtime.request_rival_quote(index, prompt, fallback) {
                            Ok(()) => {
                                self.notify("Rival transmission requested in the background.")
                            }
                            Err(error) => self.notify(error),
                        }
                    }
                }
                UiAction::UnlockNode(id) => match self.simulation.unlock(id) {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::HubUnlocked);
                        self.notify(format!("{} hub unlocked.", id.spec().name));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::Build(id, kind) => match self.simulation.build(id, kind) {
                    Ok(()) => {
                        self.audio.play(match kind {
                            BuildingKind::GpuRack => audio::SoundCue::RackPlaced,
                            BuildingKind::CoolingUnit => audio::SoundCue::CoolingPlaced,
                            BuildingKind::Uplink => audio::SoundCue::UplinkPlaced,
                        });
                        let item = match kind {
                            BuildingKind::GpuRack => "GPU rack",
                            BuildingKind::CoolingUnit => "cooling unit",
                            BuildingKind::Uplink => "network uplink",
                        };
                        self.notify(format!("{item} commissioned at {}.", id.spec().name));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::UpgradeAllRacks(id) => match self.simulation.upgrade_all_racks(id) {
                    Ok(()) => self.notify(format!("{} racks upgraded.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::UpgradeAsicFoundry(id) => {
                    match self.simulation.upgrade_asic_foundry(id) {
                        Ok(()) => self.notify(format!(
                            "{} custom ASIC / TPU fabrication expanded.",
                            id.spec().name
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::UpgradeRack(id, index) => {
                    match self.simulation.upgrade_individual_rack(id, index) {
                        Ok(()) => self.notify(format!(
                            "{} rack {} advanced by one hardware tier.",
                            id.spec().name,
                            index + 1
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::SetRackSpecialization(id, specialization) => {
                    match self.simulation.set_rack_specialization(id, specialization) {
                        Ok(()) => self.notify(format!(
                            "{} racks configured for {}.",
                            id.spec().name,
                            specialization.name()
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::SetIndividualRackSpecialization(id, index, specialization) => {
                    match self.simulation.set_individual_rack_specialization(
                        id,
                        index,
                        specialization,
                    ) {
                        Ok(()) => self.notify(format!(
                            "{} rack {} configured for {}.",
                            id.spec().name,
                            index + 1,
                            specialization.name()
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::SetOverclock(id, profile) => {
                    match self.simulation.set_overclock(id, profile) {
                        Ok(()) => self.notify(format!(
                            "{} clock profile: {}.",
                            id.spec().name,
                            profile.name()
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::UpgradePsu(id) => match self.simulation.upgrade_psu(id) {
                    Ok(()) => self.notify(format!("{} PSU capacity upgraded.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::AddBackupBank(id) => match self.simulation.add_backup_bank(id) {
                    Ok(()) => self.notify(format!("{} backup bank installed.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::BuildRenewable(id, kind) => {
                    match self.simulation.build_renewable(id, kind) {
                        Ok(()) => self.notify(format!(
                            "{} commissioned at {}.",
                            kind.name(),
                            id.spec().name
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::UpgradeCooling(id) => match self.simulation.upgrade_cooling(id) {
                    Ok(()) => self.notify(format!("{} cooling loop upgraded.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::ExpandFloor(id) => match self.simulation.expand_floor(id) {
                    Ok(()) => self.notify(format!("{} campus floor expanded.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::UpgradeRedundancy(id) => match self.simulation.upgrade_redundancy(id) {
                    Ok(()) => self.notify(format!("{} redundancy improved.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::UpgradeInterconnect(id) => {
                    match self.simulation.upgrade_interconnect(id) {
                        Ok(()) => {
                            self.notify(format!("{} interconnect fabric upgraded.", id.spec().name))
                        }
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::UpgradeFiber(id) => match self.simulation.upgrade_fiber(id) {
                    Ok(()) => self.notify(format!("{} fiber capacity upgraded.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::ActivateRegionalIncentive(id) => {
                    match self.simulation.activate_regional_incentive(id) {
                        Ok(()) => self
                            .notify(format!("Regional incentives active at {}.", id.spec().name)),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::BuildSubseaCable(source, destination) => {
                    match self.simulation.build_subsea_cable(source, destination) {
                        Ok(()) => self.notify(format!(
                            "Private subsea cable connected {} ↔ {}.",
                            source.spec().name,
                            destination.spec().name
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::UpgradeSecurity(id) => match self.simulation.upgrade_security(id) {
                    Ok(()) => self.notify(format!("{} firewall upgraded.", id.spec().name)),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::Decommission(id, kind) => match self.simulation.decommission(id, kind) {
                    Ok(refund) => {
                        let item = match kind {
                            BuildingKind::GpuRack => "GPU rack",
                            BuildingKind::CoolingUnit => "cooling unit",
                            BuildingKind::Uplink => "fiber uplink",
                        };
                        self.notify(format!("Salvaged {item} for ${refund:.0}."));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::AutoBalanceCooling(id) => {
                    match self.simulation.auto_balance_cooling(id) {
                        Ok(count) => self.notify(format!(
                            "Auto-balance added {count} cooling unit(s) at {}.",
                            id.spec().name
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::Save => self.save_empire(),
                UiAction::Load => self.load_empire(),
                UiAction::AcceptContract(index) => match self.simulation.accept_contract(index) {
                    Ok(()) => self.notify("Contract accepted. Performance monitoring started."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::StartTraining(model, allocation) => {
                    match self.simulation.start_training(model, allocation) {
                        Ok(()) => self.notify(format!("{} training started.", model.name())),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::CreateModel(draft) => {
                    let model_name = draft.name.clone();
                    match self.simulation.create_custom_model(draft) {
                        Ok(_) => self.notify(format!("{model_name} entered the training queue.")),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::RollbackModel(model_id) => {
                    match self.simulation.rollback_model(model_id) {
                        Ok(()) => self.notify("Training resumed from the last checkpoint."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::TuneModel(model_id) => {
                    match self.simulation.tune_model_learning_rate(model_id) {
                        Ok(rate) => self.notify(format!("Learning rate reduced to {rate:.5}.")),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::SetModelHosting(model_id, hosted) => {
                    match self.simulation.model_hosting(model_id, hosted) {
                        Ok(()) => self.notify(if hosted {
                            "Model API hosting is live."
                        } else {
                            "Model API hosting stopped."
                        }),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::SetModelOpenSource(model_id, open_source) => {
                    match self.simulation.set_model_open_source(model_id, open_source) {
                        Ok(()) => {
                            if open_source {
                                self.audio.play(audio::SoundCue::ModelReleased);
                                self.notify("Model released to the community. +100 reputation.");
                            } else {
                                self.notify("Model source is now closed.");
                            }
                        }
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::SetModelQuantization(model_id, quantization) => {
                    if let Err(error) = self
                        .simulation
                        .set_model_quantization(model_id, quantization)
                    {
                        self.notify(error.to_string());
                    }
                }
                UiAction::SetModelPrice(model_id, price) => {
                    if let Err(error) = self.simulation.set_model_price(model_id, price) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::UpgradeModelContext(model_id) => {
                    match self.simulation.upgrade_model_context(model_id) {
                        Ok(tokens) => {
                            self.notify(format!("Context window expanded to {} tokens.", tokens))
                        }
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::EvaluateModelSafety(model_id) => {
                    match self.simulation.evaluate_model_safety(model_id) {
                        Ok(()) => self.notify("Safety and alignment evaluation passed."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::FineTuneModel(model_id, specialization) => {
                    match self.simulation.create_fine_tune(model_id, specialization) {
                        Ok(_) => self
                            .notify(format!("{} fine-tuning run queued.", specialization.name())),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::DistillModel(model_id) => {
                    match self.simulation.create_distillation(model_id) {
                        Ok(_) => self.notify("Synthetic-data distillation run queued."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::RunModelRlhf(model_id) => {
                    match self.simulation.run_model_rlhf(model_id) {
                        Ok(()) => self.notify("Human-feedback cycle improved model alignment."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::ArchiveModel(model_id) => match self.simulation.archive_model(model_id) {
                    Ok(()) => self.notify("Model sunset. Its API hosting has been stopped."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::QueueResearch(tech) => match self.simulation.queue_research(tech) {
                    Ok(()) => self.notify(format!("{} added to the research queue.", tech.name())),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::CancelResearch(index) => {
                    if let Err(error) = self.simulation.cancel_research(index) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::SetResearchFunding(funding) => {
                    if let Err(error) = self.simulation.set_research_funding(funding) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::HireStaff(staff) => match self.simulation.hire_staff(staff) {
                    Ok(()) => self.notify(format!("{} joined the operations team.", staff.name())),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::HireCandidate(candidate_id) => {
                    match self.simulation.hire_candidate(candidate_id) {
                        Ok(()) => self.notify("Specialist hired from the candidate pool."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::AssignStaff(member_id, region) => {
                    if let Err(error) = self.simulation.assign_staff(member_id, region) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::AssignExecutive(member_id, role) => {
                    if let Err(error) = self.simulation.assign_executive(member_id, role) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::SetStaffSalary(multiplier) => {
                    if let Err(error) = self.simulation.set_staff_salary_multiplier(multiplier) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::SetStaffCrunch(enabled) => {
                    self.simulation.set_staff_crunch(enabled);
                    self.notify(if enabled {
                        "Crunch mode enabled; watch staff morale and burnout."
                    } else {
                        "Crunch mode disabled."
                    });
                }
                UiAction::SetStaffAcademy(enabled) => {
                    self.simulation.set_staff_academy(enabled);
                }
                UiAction::SetStaffAutoRecruit(enabled) => {
                    self.simulation.set_staff_auto_recruit(enabled);
                }
                UiAction::UpgradeStaffOffice => match self.simulation.upgrade_staff_office() {
                    Ok(()) => self.notify("HQ office expanded; roster capacity increased."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::LayOffStaff(member_id) => {
                    match self.simulation.lay_off_staff(member_id) {
                        Ok(severance) => self.notify(format!(
                            "Specialist released with ${severance:.0} severance."
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::RefreshCandidates => match self.simulation.refresh_staff_candidates() {
                    Ok(()) => self.notify("Recruiter found a new pool of specialists."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::ConfigureContractAutoAccept(enabled, reward, stars) => {
                    if let Err(error) = self
                        .simulation
                        .configure_contract_auto_accept(enabled, reward, stars)
                    {
                        self.notify(error.to_string());
                    }
                }
                UiAction::PinContractHud(pinned) => {
                    self.simulation.set_contract_hud_pinned(pinned);
                }
                UiAction::ClaimBlackBoxGrant => match self.simulation.claim_black_box_grant() {
                    Ok(reward) => {
                        self.notify(format!(
                            "Black-box grant secured: +${reward:.0} and +500 RP."
                        ));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::StartConsortiumProject(kind) => {
                    match self.simulation.start_consortium_project(kind) {
                        Ok(()) => self.notify(format!(
                            "{} funded. Sustain the compute stages to complete it.",
                            kind.name()
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::Prestige => match self.simulation.prestige() {
                    Ok(shards) => {
                        self.audio.play(audio::SoundCue::Prestige);
                        self.notify(format!(
                            "Next-generation empire online. +{shards} compute shard(s)."
                        ));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::SetMarketPrice(price) => {
                    if let Err(error) = self.simulation.set_api_price(price) {
                        self.notify(error.to_string());
                    }
                }
                UiAction::SetRivalDifficulty(difficulty) => {
                    self.simulation.set_rival_difficulty(difficulty);
                    self.notify(format!("Market difficulty set to {}.", difficulty.name()));
                }
                UiAction::BidMarketContract(index) => {
                    match self.simulation.bid_market_contract(index) {
                        Ok(()) => self.notify("Enterprise bid submitted; maintaining its SLA."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::RespondToPoach(retain) => {
                    match self.simulation.respond_to_poach(retain) {
                        Ok(()) => self.notify(if retain {
                            "Talent retained with a matching offer."
                        } else {
                            "Talent transfer accepted."
                        }),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::CounterPoach(index) => match self.simulation.counter_poach(index) {
                    Ok(()) => self.notify("Rival researcher recruited."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::AcquireRival(index) => match self.simulation.acquire_rival(index) {
                    Ok(()) => self.notify("Acquisition complete. Rival hubs integrated."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::StartComputeAlliance(index) => {
                    match self.simulation.start_compute_alliance(index) {
                        Ok(()) => self.notify("Compute-sharing alliance active for 120 seconds."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::StartJointVenture(index) => {
                    match self.simulation.start_joint_venture(index) {
                        Ok(()) => {
                            self.notify("Joint venture launched; rewards arrive at completion.")
                        }
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::LaunchPrCampaign(campaign) => {
                    match self.simulation.launch_pr_campaign(campaign) {
                        Ok(()) => self.notify(format!("{} is live.", campaign.name())),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::InvestInRival(index, amount) => {
                    match self.simulation.invest_in_rival(index, amount) {
                        Ok(()) => self.notify(format!("${amount:.0} startup investment placed.")),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::BuyBackEquity(amount) => match self.simulation.buy_back_equity(amount) {
                    Ok(()) => self.notify("Equity buyback boosts compute for 120 seconds."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::BidChipAuction => match self.simulation.bid_chip_auction() {
                    Ok(()) => self.notify("GPU shipment secured and installed at Tokyo HQ."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::SetSimSpeed(speed) => {
                    self.ui_state.sim_speed = speed;
                }
                UiAction::ToggleMute => {
                    self.config.muted = !self.config.muted;
                    Self::save_settings(&self.config);
                    self.notify(if self.config.muted {
                        "Audio muted [M]."
                    } else {
                        "Audio unmuted [M]."
                    });
                }
                UiAction::BuyBoost(kind) => match self.simulation.buy_boost(kind) {
                    Ok(()) => self.notify(format!("Purchased {}.", kind.name())),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::ActivateBoost(kind) => match self.simulation.activate_boost(kind) {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::LevelUp);
                        self.notify(format!("Activated {}!", kind.name()));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::RedeemPromoCode(code) => match self.simulation.redeem_promo_code(&code) {
                    Ok(msg) => {
                        self.audio.play(audio::SoundCue::LevelUp);
                        self.ui_state.promo_code_input.clear();
                        self.notify(msg);
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::TakeLoan(amount) => match self.simulation.take_loan(amount) {
                    Ok(()) => self.notify(format!("Borrowed ${amount:.0} from the bank.")),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::RepayLoan(amount) => match self.simulation.repay_loan(amount) {
                    Ok(()) => self.notify("Loan payment applied."),
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::BuyPrestigePerk(perk) => match self.simulation.buy_prestige_perk(perk) {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::Prestige);
                        self.notify(format!("Upgraded {}!", perk.name()));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::ToggleSeasonalEvent => {
                    self.simulation.toggle_seasonal_event();
                    self.notify(if self.simulation.seasonal_winter_enabled {
                        "Winter / XMAS event enabled (-15% ambient cooling + snow)."
                    } else {
                        "Winter / XMAS event disabled."
                    });
                }
                UiAction::ToggleSandboxMode => {
                    self.simulation.toggle_sandbox_mode();
                    self.notify(if self.simulation.sandbox_mode {
                        "Sandbox / Creative Mode enabled!"
                    } else {
                        "Sandbox / Creative Mode disabled."
                    });
                }
                UiAction::SaveSlot(slot) => {
                    self.config.active_save_slot = slot;
                    Self::save_settings(&self.config);
                    match self.simulation.save_slot(slot) {
                        Ok(()) => self.notify(format!("Empire saved to save_{slot}.json.")),
                        Err(error) => {
                            logger::log_error(&format!("Save slot {slot} failed: {error:#}"));
                            self.notify(format!("Save failed: {error}"));
                        }
                    }
                }
                UiAction::LoadSlot(slot) => {
                    self.config.active_save_slot = slot;
                    Self::save_settings(&self.config);
                    match Simulation::load_slot(slot) {
                        Ok((sim, offline)) => {
                            self.simulation = sim;
                            self.ui_state.offline_summary = offline;
                            self.ui_state.screen = GameScreen::Playing;
                            self.notify(format!("Loaded save_{slot}.json."));
                        }
                        Err(error) => {
                            logger::log_error(&format!("Load slot {slot} failed: {error:#}"));
                            self.notify(format!("Load failed: {error}"));
                        }
                    }
                }
                UiAction::ImportSaveJson(json) => match Simulation::import_save_json(&json) {
                    Ok(sim) => {
                        self.simulation = sim;
                        self.ui_state.screen = GameScreen::Playing;
                        self.notify("Imported save JSON successfully.");
                    }
                    Err(error) => self.notify(format!("Import failed: {error}")),
                },
                UiAction::ApplyBalancePack(pack, file_name) => {
                    let name = pack.name.clone();
                    self.simulation.set_balance_pack(pack);
                    self.config.active_mod_pack = file_name;
                    Self::save_settings(&self.config);
                    self.notify(format!("Applied balance pack: {name}."));
                }
                UiAction::LoadModFile(file) => match BalancePack::load_file(&file) {
                    Ok(pack) => {
                        let name = pack.name.clone();
                        self.simulation.set_balance_pack(pack);
                        self.config.active_mod_pack = Some(file);
                        Self::save_settings(&self.config);
                        self.notify(format!("Loaded mod balance pack: {name}."));
                    }
                    Err(error) => self.notify(format!("Mod load failed: {error}")),
                },
                UiAction::OpenShortcuts => {
                    self.ui_state.show_shortcuts_modal = !self.ui_state.show_shortcuts_modal;
                }
                UiAction::ToggleGovernor(region) => {
                    self.simulation.toggle_auto_overclock_governor(region);
                    let enabled = self.simulation.node(region).auto_overclock_governor;
                    self.notify(if enabled {
                        "Auto-Overclock Governor enabled (84°C/70°C)."
                    } else {
                        "Auto-Overclock Governor disabled."
                    });
                }
                UiAction::SaveBlueprint(region, name) => {
                    match self.simulation.save_hub_blueprint(region, name) {
                        Ok(()) => self.notify("Hub blueprint saved."),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::ApplyBlueprint(region, idx) => {
                    match self.simulation.apply_hub_blueprint(region, idx) {
                        Ok(built) => {
                            self.notify(format!("Stamped blueprint ({built} units built)."))
                        }
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::TogglePowerArbitrage => {
                    self.simulation.toggle_smart_power_arbitrage();
                    self.notify(if self.simulation.smart_power_arbitrage {
                        "Smart Power Arbitrage enabled (+12% training speed)."
                    } else {
                        "Smart Power Arbitrage disabled."
                    });
                }
                UiAction::RollingUpgradeRack(region) => {
                    match self.simulation.rolling_upgrade_rack(region) {
                        Ok(idx) => self.notify(format!(
                            "Zero-downtime rolling upgrade completed on rack #{}.",
                            idx + 1
                        )),
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::UnlockOrbitalDc => match self.simulation.unlock_orbital_dc() {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::HubUnlocked);
                        self.notify("Orbital Data Center launched!");
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::AddOrbitalRack => match self.simulation.add_orbital_rack() {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::RackPlaced);
                        self.notify("Orbital Solar Rack deployed.");
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::UnlockUnderseaDc => match self.simulation.unlock_undersea_dc() {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::HubUnlocked);
                        self.notify("Undersea Data Center deployed!");
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::AddUnderseaPod => match self.simulation.add_undersea_pod() {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::RackPlaced);
                        self.notify("Undersea Liquid Pod deployed.");
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::AgiCrisisAction(stabilize) => {
                    match self.simulation.agi_crisis_action(stabilize) {
                        Ok(()) => {
                            if self.simulation.agi_crisis.resolved {
                                self.audio.play(audio::SoundCue::LevelUp);
                                self.notify("AGI Alignment Crisis resolved! +2 Prestige Shards.");
                            } else {
                                self.notify("Alignment containment applied.");
                            }
                        }
                        Err(error) => self.notify(error.to_string()),
                    }
                }
                UiAction::StartScenario(kind) => match self.simulation.start_scenario(kind) {
                    Ok(()) => {
                        self.audio.play(audio::SoundCue::NewsAlert);
                        self.notify(format!("Scenario started: {}", kind.name()));
                    }
                    Err(error) => self.notify(error.to_string()),
                },
                UiAction::SetBranding(name, hq, rgb, emblem) => {
                    self.simulation.set_branding(name, hq, rgb, emblem);
                    self.notify("Custom branding updated.");
                }
                UiAction::DismissBoardReport => {
                    self.simulation.pending_board_report = None;
                }
            }
        }

        if self.last_autosave.elapsed() >= Duration::from_secs(60) {
            self.save_empire();
            self.last_autosave = Instant::now();
        }

        let Some(renderer) = self.renderer.as_mut() else {
            return;
        };
        let Some(egui_state) = self.egui_state.as_mut() else {
            return;
        };
        let mut rendered_frame = false;
        match renderer.render(&self.egui_context, egui_state, &output) {
            Ok(render_time) => {
                self.last_render_time = render_time;
                rendered_frame = true;
                if self.smoke_test_frames_remaining > 0 {
                    logger::log_info(&format!(
                        "Smoke-test frame presented: screen={frame_screen:?}, egui_shapes={}.",
                        output.shapes.len()
                    ));
                }
                if !self.first_frame_logged {
                    let size = window.inner_size();
                    logger::log_info(&format!(
                        "First frame presented: screen={:?}, viewport={}x{}, egui_shapes={}.",
                        frame_screen,
                        size.width,
                        size.height,
                        output.shapes.len()
                    ));
                    self.first_frame_logged = true;
                }
            }
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                let size = window.inner_size();
                renderer.resize(size.width, size.height);
            }
            Err(wgpu::SurfaceError::Timeout) => {}
            Err(wgpu::SurfaceError::OutOfMemory) => {
                eprintln!("GPU ran out of memory; closing safely.");
                if self.smoke_test_frames_remaining > 0 {
                    self.startup_error =
                        Some("Graphics smoke test failed: GPU out of memory.".into());
                }
                event_loop.exit();
            }
            Err(wgpu::SurfaceError::Other) => {
                eprintln!("The graphics surface reported an unrecoverable error.");
                if self.smoke_test_frames_remaining > 0 {
                    self.startup_error =
                        Some("Graphics smoke test failed: unrecoverable surface error.".into());
                }
                event_loop.exit();
            }
        }
        if let Some(screenshot_result) = renderer.take_screenshot_result() {
            self.ui_state.screenshot_mode = false;
            match screenshot_result {
                Ok(path) => self.notify(format!("Screenshot saved to {}.", path.display())),
                Err(error) => self.notify(error),
            }
        }

        self.frames_in_sample += 1;
        if self.fps_sample_start.elapsed() >= Duration::from_secs(1) {
            self.fps = self.frames_in_sample as f32 / self.fps_sample_start.elapsed().as_secs_f32();
            self.frames_in_sample = 0;
            self.fps_sample_start = Instant::now();
        }
        if rendered_frame && self.smoke_test_frames_remaining > 0 {
            self.smoke_test_frames_remaining -= 1;
            println!(
                "Graphics smoke test rendered a frame; {} remaining.",
                self.smoke_test_frames_remaining
            );
        }
        if self.smoke_test_started_at.is_some() && self.smoke_test_frames_remaining == 0 {
            let models_settled = !matches!(self.ui_state.advisor_status, AiStatus::Starting(_))
                && !matches!(self.ui_state.rivals_status, AiStatus::Starting(_));
            if models_settled {
                event_loop.exit();
            } else if self
                .smoke_test_started_at
                .is_some_and(|started| started.elapsed() >= Duration::from_secs(30))
            {
                self.startup_error = Some(
                    "Graphics smoke test timed out waiting for the AI model status.".to_owned(),
                );
                event_loop.exit();
            }
        }
    }

    fn save_settings(config: &GameConfig) {
        if let Err(error) = config.save() {
            eprintln!("Could not save settings: {error:#}");
        }
    }

    fn toggle_borderless(config: &mut GameConfig, window: &Window) {
        config.display_mode = if config.display_mode == DisplayMode::Windowed {
            DisplayMode::Borderless
        } else {
            DisplayMode::Windowed
        };
        Self::apply_window_settings(window, config);
        Self::save_settings(config);
    }

    fn apply_window_settings(window: &Window, config: &GameConfig) {
        let monitor = window.current_monitor();
        let monitor_size = monitor
            .as_ref()
            .map(|monitor| {
                let size = monitor.size();
                (size.width, size.height.saturating_sub(80))
            })
            .unwrap_or((1600, 900));
        let target_size = config.resolution.safe_dimensions(monitor_size);
        let fullscreen = match config.display_mode {
            DisplayMode::Windowed => None,
            DisplayMode::Borderless => Some(Fullscreen::Borderless(monitor.clone())),
            DisplayMode::Exclusive => {
                let video_mode = monitor.as_ref().and_then(|monitor| {
                    monitor.video_modes().min_by_key(|mode| {
                        let size = mode.size();
                        size.width.abs_diff(target_size.0) + size.height.abs_diff(target_size.1)
                    })
                });
                video_mode
                    .map(Fullscreen::Exclusive)
                    .or_else(|| Some(Fullscreen::Borderless(monitor.clone())))
            }
        };
        window.set_fullscreen(fullscreen);
        if config.display_mode == DisplayMode::Windowed {
            let _ = window
                .request_inner_size(winit::dpi::PhysicalSize::new(target_size.0, target_size.1));
        }
    }

    fn notify(&mut self, message: impl Into<String>) {
        let message = message.into();
        self.ui_state.notification_history.push(message.clone());
        if self.ui_state.notification_history.len() > 100 {
            self.ui_state.notification_history.remove(0);
        }

        self.ui_state.add_toast(message.clone());
        self.ui_state.notification = Some(message);
        self.notification_until = Some(Instant::now() + Duration::from_secs(5));
    }

    fn place_data_center(&mut self, latitude: f64, longitude: f64) {
        let land = crate::geo::is_land(latitude, longitude);
        let spacing_ok = sim::has_enough_spacing(
            latitude,
            longitude,
            &self.simulation.all_data_center_locations(),
        );
        let cash_ok = self.simulation.credits.is_finite()
            && self.simulation.credits >= sim::DATA_CENTER_BUILD_COST;
        let cap_ok = self.simulation.player_data_center_count() < sim::MAX_DATA_CENTERS_PER_CORP;
        let result = self.simulation.place_data_center(latitude, longitude);
        logger::log_info(&format!(
            "Build placement attempt: lat={latitude:.6}, lon={longitude:.6}, is_land={land}, spacing_ok={spacing_ok}, cash_ok={cash_ok}, cap_ok={cap_ok}, result={}",
            match &result {
                Ok(()) => "placed".to_owned(),
                Err(error) => format!("rejected: {error}"),
            }
        ));
        match result {
            Ok(()) => {
                self.audio.play(audio::SoundCue::HubUnlocked);
                self.notify(format!(
                    "Data center built at {latitude:.2}°, {longitude:.2}° for ${:.0}. Connected to your nearest hub.",
                    sim::DATA_CENTER_BUILD_COST
                ));
            }
            Err(error) => self.notify(error.to_string()),
        }
    }

    fn notify_at_node(
        &mut self,
        region: sim::RegionId,
        popup: String,
        color: [u8; 3],
        message: String,
    ) {
        self.ui_state.show_world_popup(region, popup, color);
        self.notify(message);
    }

    fn flush_pending_settings(&mut self) {
        if self.config_save_deadline.take().is_some() {
            Self::save_settings(&self.config);
        }
    }

    fn handle_simulation_events(&mut self, events: Vec<SimulationEvent>) {
        for event in events {
            match event {
                SimulationEvent::ContractCompleted(reward) => {
                    self.audio.play(audio::SoundCue::ContractComplete);
                    self.notify(format!("Contract completed +${reward:.0}"));
                }
                SimulationEvent::ContractFailed => {
                    self.audio.play(audio::SoundCue::ContractFailed);
                    self.notify("Contract failed. Reputation penalty applied.");
                }
                SimulationEvent::ContractBreached(category, penalty) => {
                    self.notify(format!(
                        "{category} SLA breach: ${penalty:.0} penalty and reputation lost."
                    ));
                }
                SimulationEvent::ContractRetainerPaid(reward) => {
                    self.notify(format!("Retainer renewed · +${reward:.0}."));
                }
                SimulationEvent::ContractAutoAccepted(category) => {
                    self.notify(format!("Auto-accepted qualifying {category} contract."));
                }
                SimulationEvent::ConsortiumStageCompleted(project, stage) => {
                    self.notify(format!(
                        "{} reached consortium stage {stage}/3.",
                        project.name()
                    ));
                }
                SimulationEvent::ConsortiumProjectCompleted(project, reward) => {
                    self.audio.play(audio::SoundCue::ContractComplete);
                    self.notify(format!(
                        "{} megaproject completed · +${reward:.0} and 50 REP.",
                        project.name()
                    ));
                }
                SimulationEvent::TrophyEarned(trophy) => {
                    self.notify(format!("Milestone trophy earned: {}.", trophy.name()));
                }
                SimulationEvent::StaffStrike => {
                    self.notify("Staff strike! Network output is temporarily reduced.");
                }
                SimulationEvent::StaffResigned(name) => {
                    self.notify(format!("{name} resigned after morale collapsed."));
                }
                SimulationEvent::ModelCompleted(model) => {
                    self.audio.play(audio::SoundCue::ModelComplete);
                    self.notify(format!("{} training complete.", model.name()));
                }
                SimulationEvent::FrontierModelCompleted(model_id) => {
                    self.audio.play(audio::SoundCue::ModelComplete);
                    let name = self
                        .simulation
                        .model_lab
                        .model(model_id)
                        .map(|model| model.draft.name.as_str())
                        .unwrap_or("Frontier model");
                    self.notify(format!("{name} training complete. Benchmarks are ready."));
                }
                SimulationEvent::TrainingDiverged(model_id) => {
                    self.audio.play(audio::SoundCue::TrainingDiverged);
                    let name = self
                        .simulation
                        .model_lab
                        .model(model_id)
                        .map(|model| model.draft.name.as_str())
                        .unwrap_or("Training run");
                    self.notify(format!(
                        "{name} diverged. Roll back or tune its learning rate."
                    ));
                }
                SimulationEvent::ModelBreakthrough(model_id) => {
                    self.audio.play(audio::SoundCue::ModelBreakthrough);
                    let name = self
                        .simulation
                        .model_lab
                        .model(model_id)
                        .map(|model| model.draft.name.as_str())
                        .unwrap_or("Frontier model");
                    self.notify(format!(
                        "{name} achieved an emergent ability! Permanent TPS +15%."
                    ));
                }
                SimulationEvent::ModelPrDisaster(model_id, fine) => {
                    let name = self
                        .simulation
                        .model_lab
                        .model(model_id)
                        .map(|model| model.draft.name.as_str())
                        .unwrap_or("Hosted model");
                    self.notify(format!(
                        "{name} triggered a safety incident. ${fine:.0} fine, reputation lost."
                    ));
                }
                SimulationEvent::PowerBreakerTrip(id) => {
                    self.audio.play(audio::SoundCue::Overheating);
                    self.notify(format!(
                        "{} PSU breaker tripped. Reduce load or upgrade its power supply.",
                        id.spec().name
                    ));
                }
                SimulationEvent::GridOutage(id) => {
                    let has_backup = self.simulation.node(id).backup_banks > 0;
                    self.notify(if has_backup {
                        format!(
                            "{} grid outage. UPS banks are carrying the site.",
                            id.spec().name
                        )
                    } else {
                        format!(
                            "{} grid outage. Facility power is interrupted.",
                            id.spec().name
                        )
                    });
                }
                SimulationEvent::GridRestored(id) => {
                    self.notify(format!("{} regional grid restored.", id.spec().name));
                }
                SimulationEvent::NetworkAttack(id) => {
                    self.notify(format!(
                        "{} is mitigating a DDoS traffic spike.",
                        id.spec().name
                    ));
                }
                SimulationEvent::OverclockThermalSpike(id) => {
                    self.audio.play(audio::SoundCue::Overheating);
                    self.notify(format!(
                        "{} overdrive caused a thermal spike. Check rack wear and cooling.",
                        id.spec().name
                    ));
                }
                SimulationEvent::NodeOverheated(id) => {
                    self.audio.play(audio::SoundCue::Overheating);
                    self.notify_at_node(
                        id,
                        "OVERHEATING".to_owned(),
                        [239, 68, 68],
                        format!("{} rack overheating!", id.spec().name),
                    );
                }
                SimulationEvent::NodeRecovered(id) => {
                    self.notify_at_node(
                        id,
                        "FACILITY ONLINE".to_owned(),
                        [74, 222, 128],
                        format!("{} facility recovered.", id.spec().name),
                    );
                }
                SimulationEvent::ResearchCompleted(tech) => {
                    let level = self.simulation.research_level(tech);
                    self.audio.play(audio::SoundCue::TechUnlocked);
                    self.notify(format!(
                        "{} researched · {}{}.",
                        tech.name(),
                        tech.benefit(),
                        if tech.repeatable() {
                            format!(" (Lv. {level})")
                        } else {
                            String::new()
                        }
                    ));
                }
                SimulationEvent::PredictiveFailure(id, seconds) => {
                    self.audio.play(audio::SoundCue::Overheating);
                    self.notify(format!(
                        "{} predicted to trip in {:.0}s. Reduce load or improve cooling.",
                        id.spec().name,
                        seconds
                    ));
                }
                SimulationEvent::WeatherEvent(id, temperature_delta, duration) => {
                    self.notify_at_node(
                        id,
                        format!("HEATWAVE +{temperature_delta:.0}°C"),
                        [251, 146, 60],
                        format!(
                            "{} weather surge +{temperature_delta:.0}°C for {duration:.0}s.",
                            id.spec().name
                        ),
                    );
                }
                SimulationEvent::TechnologyStolen(tech) => {
                    self.notify(format!(
                        "Rival espionage stole unpatented research: {}.",
                        tech.name()
                    ));
                }
                SimulationEvent::RivalExpanded(name, region) => {
                    self.notify(format!("{name} expanded into {}.", region.spec().name));
                }
                SimulationEvent::RivalModelReleased(name, model, elo) => {
                    self.notify(format!("{name} released {model} · ELO {elo}."));
                }
                SimulationEvent::RivalOutage(name) => {
                    self.notify(format!("{name} outage: global inference demand surges 3×."));
                }
                SimulationEvent::RivalWonMarketContract(name, contract) => {
                    self.notify(format!("{name} won the {contract} enterprise bid."));
                }
                SimulationEvent::RivalWonChipAuction(name) => {
                    self.notify(format!(
                        "{name} secured the GPU shipment and expanded its fleet."
                    ));
                }
                SimulationEvent::GpuShortage => {
                    self.notify("Global GPU shortage: rack prices doubled; shipment auction open.");
                }
                SimulationEvent::TalentPoaching => {
                    let details = self.simulation.market.pending_poach.as_ref().map(|offer| {
                        let rival = self
                            .simulation
                            .rivals
                            .get(offer.rival_index)
                            .map_or("A rival", |rival| rival.name.as_str());
                        format!(
                            "{rival} is bidding ${:.0} for your {}.",
                            offer.salary_offer,
                            offer.staff.name()
                        )
                    });
                    self.notify(
                        details.unwrap_or_else(|| "A rival made a talent offer.".to_owned()),
                    );
                }
                SimulationEvent::MarketAuctionFailed(title) => {
                    self.notify(format!(
                        "{title} SLA failed; bid deposit and reputation were lost."
                    ));
                }
                SimulationEvent::JointVentureCompleted(name) => {
                    self.notify(format!(
                        "Consortium venture with {name} completed · +$50,000 and 25 reputation."
                    ));
                }
                SimulationEvent::AntitrustScrutiny => {
                    self.notify("Market dominance triggered regulatory scrutiny and a tax.");
                }
                SimulationEvent::GlobalBlackout(secs) => {
                    self.audio.play(audio::SoundCue::NewsAlert);
                    self.notify(format!(
                        "GLOBAL BLACKOUT ({secs:.0}s): Grid offline — hubs running on UPS & renewables!"
                    ));
                }
                SimulationEvent::GlobalBlackoutEnded => {
                    self.notify("Global power grid restored.");
                }
                SimulationEvent::SolarStormFiberCut(cable) => {
                    self.audio.play(audio::SoundCue::NewsAlert);
                    if cable.is_some() {
                        self.notify(
                            "SOLAR STORM: Subsea fiber cable damaged; auto-repair in progress.",
                        );
                    } else {
                        self.notify("SOLAR STORM: High-altitude interference detected.");
                    }
                }
                SimulationEvent::MacroCycleChanged(cycle) => {
                    self.audio.play(audio::SoundCue::NewsAlert);
                    self.notify(format!("Macro Economy Shift: {}", cycle.name()));
                }
                SimulationEvent::EmergencyBailout(amount) => {
                    self.audio.play(audio::SoundCue::NewsAlert);
                    self.notify(format!(
                        "EMERGENCY BAILOUT: +${amount:.0} granted to prevent bankruptcy."
                    ));
                }
                SimulationEvent::AchievementUnlocked(id) => {
                    self.audio.play(audio::SoundCue::LevelUp);
                    self.notify(format!("Achievement Unlocked: {}!", id.title()));
                }
                SimulationEvent::GovernorThrottled(region) => {
                    self.notify(format!(
                        "{} Auto-Governor dropped clocks to Eco at 84°C.",
                        region.spec().name
                    ));
                }
                SimulationEvent::GovernorRestored(region) => {
                    self.notify(format!(
                        "{} Auto-Governor restored overclock at 70°C.",
                        region.spec().name
                    ));
                }
                SimulationEvent::AgiCrisisTriggered => {
                    self.audio.play(audio::SoundCue::NewsAlert);
                    self.notify("ENDGAME ALERT: AGI Alignment Crisis triggered!");
                }
                SimulationEvent::AgiCrisisResolved => {
                    self.audio.play(audio::SoundCue::LevelUp);
                    self.notify("AGI Alignment Crisis resolved! +2 Prestige Shards on reset.");
                }
                SimulationEvent::ScenarioCompleted(kind, reward) => {
                    self.audio.play(audio::SoundCue::ContractComplete);
                    self.notify(format!(
                        "Scenario Complete ({}): +${reward:.0} + 1 Shard!",
                        kind.name()
                    ));
                }
                SimulationEvent::ScenarioFailed(kind) => {
                    self.audio.play(audio::SoundCue::ContractFailed);
                    self.notify(format!("Scenario Failed: {}", kind.name()));
                }
                SimulationEvent::BoardReportReady(report) => {
                    self.audio.play(audio::SoundCue::NewsAlert);
                    self.notify(format!(
                        "Week {} Board Report ready ({:+.1}% growth).",
                        report.week, report.growth_pct
                    ));
                }
            }
        }
    }

    fn save_empire(&mut self) {
        let slot = self.config.active_save_slot;
        match self.simulation.save_slot(slot) {
            Ok(()) => self.notify(format!("Empire saved to save_{slot}.json.")),
            Err(error) => {
                logger::log_error(&format!("Could not save empire: {error:#}"));
                eprintln!("Could not save empire: {error:#}");
                self.notify(format!("Save failed: {error}"));
            }
        }
        self.last_autosave = Instant::now();
    }

    fn load_empire(&mut self) {
        let slot = self.config.active_save_slot;
        match Simulation::load_slot(slot) {
            Ok((simulation, offline)) => {
                self.simulation = simulation;
                self.ui_state.offline_summary = offline;
                self.ui_state.screen = GameScreen::Playing;
                self.notify(format!("Empire loaded from save_{slot}.json."));
                self.last_autosave = Instant::now();
            }
            Err(error) => {
                logger::log_error(&format!("Could not load empire: {error:#}"));
                eprintln!("Could not load empire: {error:#}");
                self.notify(format!("Load failed: {error}"));
            }
        }
    }
}

impl Drop for GameApp {
    fn drop(&mut self) {
        self.flush_pending_settings();
    }
}

impl ApplicationHandler for GameApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        if let Err(error) = self.create_window(event_loop) {
            self.startup_error = Some(format!("{error:#}"));
            eprintln!("Could not initialize NEURAL CORE: {error:#}");
            event_loop.exit();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = self.window.as_ref().map(Arc::clone) else {
            return;
        };
        if window_id != window.id() {
            return;
        }
        let response = self
            .egui_state
            .as_mut()
            .map(|state| state.on_window_event(window.as_ref(), &event));
        let event_consumed = response.is_some_and(|result| result.consumed);
        let cursor_moved = matches!(&event, WindowEvent::CursorMoved { .. });
        let left_released = matches!(
            &event,
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: winit::event::MouseButton::Left,
                ..
            }
        );
        let right_button_event = matches!(
            &event,
            WindowEvent::MouseInput {
                button: winit::event::MouseButton::Right,
                ..
            }
        );
        let right_released = matches!(
            &event,
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: winit::event::MouseButton::Right,
                ..
            }
        );
        let placement_mode = self.ui_state.data_center_placement_mode;
        let allow_map_interaction = self.ui_state.screen == GameScreen::Playing && !event_consumed;
        if placement_mode && (left_released || right_button_event) {
            logger::log_info(&format!(
                "Build-mode pointer event: event={event:?}, consumed_by_ui={event_consumed}, map_interaction={allow_map_interaction}"
            ));
        }
        let renderer_interaction = allow_map_interaction;
        let mut clicked_node = None;
        let mut clicked_location = None;
        let mut right_clicked_location = None;
        if cursor_moved || allow_map_interaction || left_released || right_button_event {
            if let Some(renderer) = self.renderer.as_mut() {
                let size = window.inner_size();
                clicked_node = renderer.handle_map_event(
                    &event,
                    [size.width, size.height],
                    renderer_interaction,
                );
                if left_released {
                    clicked_location = renderer.take_click_location();
                }
                if right_released {
                    right_clicked_location = renderer.take_right_click_location();
                }
            }
        }
        if right_released && allow_map_interaction {
            if let Some((latitude, longitude)) = right_clicked_location {
                let validation = self
                    .simulation
                    .validate_data_center_position(latitude, longitude);
                let (can_build, reason) = match validation {
                    Ok(()) => (true, "Valid land site — ready to build.".to_owned()),
                    Err(error) => (false, error.to_string()),
                };
                let scale = window.scale_factor();
                let (cursor_x, cursor_y) = self
                    .renderer
                    .as_ref()
                    .map_or((0.0, 0.0), |renderer| renderer.cursor_position());
                self.ui_state.build_site_context = Some(ui::BuildSiteContext {
                    latitude,
                    longitude,
                    position: egui::pos2((cursor_x / scale) as f32, (cursor_y / scale) as f32),
                    can_build,
                    reason,
                });
            }
        } else if !placement_mode {
            if let Some(id) = clicked_node {
                self.ui_state.select_node(id);
                self.audio.play(audio::SoundCue::NodeClick);
            }
        } else if placement_mode && left_released && !event_consumed {
            if let Some((latitude, longitude)) = clicked_location {
                self.place_data_center(latitude, longitude);
            } else {
                logger::log_info(
                    "Build placement attempt: lat=none, lon=none, is_land=false, spacing_ok=false, cash_ok=false, cap_ok=false, result=no visible globe hit or click was a drag.",
                );
                self.notify(
                    "No data center placed: click a visible globe surface without dragging.",
                );
            }
        } else if placement_mode && left_released && event_consumed {
            let size = window.inner_size();
            let viewport = [size.width, size.height];
            let location = self
                .renderer
                .as_ref()
                .and_then(|renderer| renderer.cursor_location(viewport));
            if let Some((latitude, longitude)) = location {
                let land = crate::geo::is_land(latitude, longitude);
                let spacing_ok = sim::has_enough_spacing(
                    latitude,
                    longitude,
                    &self.simulation.all_data_center_locations(),
                );
                let cash_ok = self.simulation.credits.is_finite()
                    && self.simulation.credits >= sim::DATA_CENTER_BUILD_COST;
                let cap_ok =
                    self.simulation.player_data_center_count() < sim::MAX_DATA_CENTERS_PER_CORP;
                logger::log_info(&format!(
                    "Build placement attempt: lat={latitude:.6}, lon={longitude:.6}, is_land={land}, spacing_ok={spacing_ok}, cash_ok={cash_ok}, cap_ok={cap_ok}, result=rejected: UI consumed the click."
                ));
            } else {
                logger::log_info(
                    "Build placement attempt: lat=none, lon=none, is_land=false, spacing_ok=false, cash_ok=false, cap_ok=false, result=rejected: UI consumed the click before a globe hit.",
                );
            }
        }

        match event {
            WindowEvent::Focused(false)
                if self.config.pause_on_focus_loss
                    && self.ui_state.screen == GameScreen::Playing
                    && self.ui_state.sim_speed > 0.0 =>
            {
                self.focus_paused_speed = Some(self.ui_state.sim_speed);
                self.ui_state.sim_speed = 0.0;
            }
            WindowEvent::Focused(true) => {
                if let Some(speed) = self.focus_paused_speed.take() {
                    if self.ui_state.screen == GameScreen::Playing && self.ui_state.sim_speed == 0.0
                    {
                        self.ui_state.sim_speed = speed;
                    }
                }
            }
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                let size = window.inner_size();
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                if let PhysicalKey::Code(key) = event.physical_key {
                    let typing = self.egui_context.wants_keyboard_input();
                    match key {
                        KeyCode::Escape => {
                            self.ui_state.build_site_context = None;
                            if self.ui_state.data_center_placement_mode {
                                self.ui_state.data_center_placement_mode = false;
                                self.ui_state.placement_preview = None;
                                logger::log_info("Build mode cancelled by Escape.");
                                self.notify("Data center placement cancelled.");
                            } else if !self.ui_state.close_command_palette() {
                                if self.ui_state.show_shortcuts_modal {
                                    self.ui_state.show_shortcuts_modal = false;
                                } else {
                                    if self.ui_state.screen == GameScreen::Settings {
                                        self.flush_pending_settings();
                                    }
                                    self.ui_state.escape();
                                }
                            }
                        }
                        KeyCode::F1 => {
                            self.ui_state.show_shortcuts_modal =
                                !self.ui_state.show_shortcuts_modal;
                        }
                        KeyCode::KeyK
                            if self.egui_context.input(|input| input.modifiers.ctrl)
                                && self.ui_state.screen == GameScreen::Playing =>
                        {
                            self.ui_state.toggle_command_palette();
                        }
                        KeyCode::Space
                            if !typing && self.ui_state.screen == GameScreen::Playing =>
                        {
                            self.ui_state.sim_speed = if self.ui_state.sim_speed == 0.0 {
                                1.0
                            } else {
                                0.0
                            };
                        }
                        KeyCode::Digit1
                            if !typing && self.ui_state.screen == GameScreen::Playing =>
                        {
                            self.ui_state.sim_speed = 1.0;
                        }
                        KeyCode::Digit2
                            if !typing && self.ui_state.screen == GameScreen::Playing =>
                        {
                            self.ui_state.sim_speed = 2.0;
                        }
                        KeyCode::Digit3
                            if !typing && self.ui_state.screen == GameScreen::Playing =>
                        {
                            self.ui_state.sim_speed = 4.0;
                        }
                        KeyCode::KeyM if !typing => {
                            self.config.muted = !self.config.muted;
                            Self::save_settings(&self.config);
                        }
                        KeyCode::F11 => {
                            Self::toggle_borderless(&mut self.config, window.as_ref());
                        }
                        KeyCode::Enter if self.egui_context.input(|input| input.modifiers.alt) => {
                            Self::toggle_borderless(&mut self.config, window.as_ref());
                        }
                        KeyCode::F3 => {
                            self.ui_state.profiler_visible = !self.ui_state.profiler_visible
                        }
                        KeyCode::F4 => {
                            self.config.vsync = !self.config.vsync;
                            Self::save_settings(&self.config);
                            if let Some(renderer) = self.renderer.as_mut() {
                                renderer.set_vsync(self.config.vsync);
                            }
                        }
                        KeyCode::Home => {
                            let size = window.inner_size();
                            if let Some(renderer) = self.renderer.as_mut() {
                                renderer.reset_camera([size.width, size.height]);
                            }
                        }
                        KeyCode::F12 => {
                            if !self.ui_state.screenshot_mode {
                                self.ui_state.screenshot_mode = true;
                                if let Some(renderer) = self.renderer.as_mut() {
                                    renderer.request_screenshot();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            WindowEvent::RedrawRequested => self.draw_frame(event_loop),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(window) = self.window.as_ref() {
            if let Some(fps) = self.config.fps_cap.fps() {
                let deadline = self.last_frame + Duration::from_secs_f64(1.0 / f64::from(fps));
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                if Instant::now() >= deadline {
                    window.request_redraw();
                }
            } else {
                event_loop.set_control_flow(ControlFlow::Poll);
                window.request_redraw();
            }
        }
    }
}
