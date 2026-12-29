use std::{
    num::NonZeroU32,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender, SyncSender, TryRecvError, TrySendError},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Instant,
};

use llama_cpp_2::{
    context::params::LlamaContextParams,
    llama_backend::LlamaBackend,
    llama_batch::LlamaBatch,
    model::{params::LlamaModelParams, LlamaChatMessage, LlamaChatTemplate, LlamaModel},
    sampling::LlamaSampler,
};

use crate::{
    config::{AiModelEndpoint, AiModelsConfig},
    logger,
};

const ADVISOR_QUEUE_CAPACITY: usize = 1;
const RIVAL_QUEUE_CAPACITY: usize = 3;
const MODEL_CONTEXT_TOKENS: u32 = 2_048;
const MAX_GENERATION_TOKENS: usize = 96;
const GPU_LAYER_COUNT_ALL: u32 = u32::MAX;

struct AdvisorJob {
    prompt: String,
    fallback: String,
}

struct RivalJob {
    index: usize,
    prompt: String,
    fallback: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiModelRole {
    Advisor,
    Rivals,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiDevice {
    GpuVulkan,
    CpuRam,
}

impl AiDevice {
    pub const fn label(self) -> &'static str {
        match self {
            Self::GpuVulkan => "GPU/Vulkan",
            Self::CpuRam => "CPU/RAM",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiStatus {
    Starting(String),
    Live(AiDevice),
    Offline(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AiResponse {
    Advisor { text: String, status: AiStatus },
    RivalQuote { rival_index: usize, text: String },
    ModelStatus { role: AiModelRole, status: AiStatus },
}

struct LoadedModel {
    model: LlamaModel,
    backend: Arc<LlamaBackend>,
    path: PathBuf,
    device: AiDevice,
}

pub struct AiRuntime {
    advisor_sender: Option<SyncSender<AdvisorJob>>,
    rival_sender: Option<SyncSender<RivalJob>>,
    responses: Receiver<AiResponse>,
    shutdown: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl AiRuntime {
    pub fn new(config: AiModelsConfig) -> Self {
        let (advisor_sender, advisor_receiver) = mpsc::sync_channel(ADVISOR_QUEUE_CAPACITY);
        let (rival_sender, rival_receiver) = mpsc::sync_channel(RIVAL_QUEUE_CAPACITY);
        let (response_sender, responses) = mpsc::channel();
        let (advisor_backend_sender, advisor_backend_receiver) = mpsc::sync_channel(1);
        let (rival_backend_sender, rival_backend_receiver) = mpsc::sync_channel(1);
        let shutdown = Arc::new(AtomicBool::new(false));
        let model_load_lock = Arc::new(Mutex::new(()));
        let mut workers = Vec::with_capacity(3);

        if let Some(worker) = spawn_model_worker(
            AiModelRole::Advisor,
            config.advisor,
            advisor_receiver,
            advisor_backend_receiver,
            response_sender.clone(),
            Arc::clone(&shutdown),
            Arc::clone(&model_load_lock),
            process_advisor_job,
        ) {
            workers.push(worker);
        } else {
            let _ = response_sender.send(AiResponse::ModelStatus {
                role: AiModelRole::Advisor,
                status: AiStatus::Offline(
                    "Could not start the advisor inference worker.".to_owned(),
                ),
            });
        }

        if let Some(worker) = spawn_model_worker(
            AiModelRole::Rivals,
            config.rivals,
            rival_receiver,
            rival_backend_receiver,
            response_sender.clone(),
            Arc::clone(&shutdown),
            Arc::clone(&model_load_lock),
            process_rival_job,
        ) {
            workers.push(worker);
        } else {
            let _ = response_sender.send(AiResponse::ModelStatus {
                role: AiModelRole::Rivals,
                status: AiStatus::Offline("Could not start the rival inference worker.".to_owned()),
            });
        }

        match thread::Builder::new()
            .name("neural-core-llama-backend".to_owned())
            .spawn(move || {
                let started = Instant::now();
                match LlamaBackend::init() {
                    Ok(mut backend) => {
                        backend.void_logs();
                        logger::log_info(&format!(
                            "Embedded llama.cpp backend initialized in {:.1} ms.",
                            started.elapsed().as_secs_f64() * 1_000.0
                        ));
                        let backend = Arc::new(backend);
                        let _ = advisor_backend_sender.send(Ok(Arc::clone(&backend)));
                        let _ = rival_backend_sender.send(Ok(backend));
                    }
                    Err(error) => {
                        let reason =
                            format!("Embedded llama.cpp backend initialization failed: {error}");
                        logger::log_error(&reason);
                        let _ = advisor_backend_sender.send(Err(reason.clone()));
                        let _ = rival_backend_sender.send(Err(reason));
                    }
                }
            }) {
            Ok(worker) => workers.push(worker),
            Err(error) => {
                let reason = format!("Could not start embedded llama.cpp backend worker: {error}");
                logger::log_error(&reason);
                let _ = response_sender.send(AiResponse::ModelStatus {
                    role: AiModelRole::Advisor,
                    status: AiStatus::Offline(reason.clone()),
                });
                let _ = response_sender.send(AiResponse::ModelStatus {
                    role: AiModelRole::Rivals,
                    status: AiStatus::Offline(reason),
                });
            }
        }

        Self {
            advisor_sender: Some(advisor_sender),
            rival_sender: Some(rival_sender),
            responses,
            shutdown,
            workers,
        }
    }

    pub fn request_advisor(&self, prompt: String, fallback: String) -> Result<(), &'static str> {
        let sender = self
            .advisor_sender
            .as_ref()
            .ok_or("Advisor inference worker is shutting down.")?;
        match sender.try_send(AdvisorJob { prompt, fallback }) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err("Advisor is busy; try again shortly."),
            Err(TrySendError::Disconnected(_)) => Err("Advisor inference worker is unavailable."),
        }
    }

    pub fn request_rival_quote(
        &self,
        rival_index: usize,
        prompt: String,
        fallback: String,
    ) -> Result<(), &'static str> {
        let sender = self
            .rival_sender
            .as_ref()
            .ok_or("Rival inference worker is shutting down.")?;
        match sender.try_send(RivalJob {
            index: rival_index,
            prompt,
            fallback,
        }) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => Err("Rival AI queue is full; try again shortly."),
            Err(TrySendError::Disconnected(_)) => Err("Rival inference worker is unavailable."),
        }
    }

    pub fn try_recv(&self) -> Option<AiResponse> {
        match self.responses.try_recv() {
            Ok(response) => Some(response),
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => None,
        }
    }
}

impl Drop for AiRuntime {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        drop(self.advisor_sender.take());
        drop(self.rival_sender.take());
        for worker in self.workers.drain(..) {
            if worker.join().is_err() {
                logger::log_error("An embedded AI worker panicked during shutdown.");
            }
        }
    }
}

fn spawn_model_worker<J: Send + 'static>(
    role: AiModelRole,
    endpoint: AiModelEndpoint,
    receiver: Receiver<J>,
    backend_receiver: Receiver<Result<Arc<LlamaBackend>, String>>,
    response_sender: Sender<AiResponse>,
    shutdown: Arc<AtomicBool>,
    model_load_lock: Arc<Mutex<()>>,
    process_job: fn(
        &J,
        &mut Option<LoadedModel>,
        Option<&str>,
        &AtomicBool,
        &Mutex<()>,
    ) -> AiResponse,
) -> Option<JoinHandle<()>> {
    let role_name = role_name(role);
    let name = format!("neural-core-{role_name}");
    match thread::Builder::new().name(name).spawn(move || {
        let load_started = Instant::now();
        let load_result = model_load_lock
            .lock()
            .map_err(|_| "Embedded model-load lock is poisoned.".to_owned())
            .and_then(|_guard| load_model(&endpoint, &backend_receiver, role_name));
        let (mut loaded, load_failure, status) = match load_result {
            Ok(model) => {
                let status = AiStatus::Live(model.device);
                (Some(model), None, status)
            }
            Err(reason) => {
                logger::log_error(&format!(
                    "Embedded {role_name} model load failed after {:.1} ms: {reason}",
                    load_started.elapsed().as_secs_f64() * 1_000.0
                ));
                (None, Some(reason.clone()), AiStatus::Offline(reason))
            }
        };
        let _ = response_sender.send(AiResponse::ModelStatus { role, status });

        while !shutdown.load(Ordering::Acquire) {
            let job = match receiver.recv() {
                Ok(job) => job,
                Err(_) => break,
            };
            if shutdown.load(Ordering::Acquire) {
                break;
            }
            if response_sender
                .send(process_job(
                    &job,
                    &mut loaded,
                    load_failure.as_deref(),
                    &shutdown,
                    &model_load_lock,
                ))
                .is_err()
            {
                break;
            }
        }
    }) {
        Ok(worker) => Some(worker),
        Err(error) => {
            logger::log_error(&format!(
                "Could not start embedded {role_name} inference worker: {error}"
            ));
            None
        }
    }
}

fn load_model(
    endpoint: &AiModelEndpoint,
    backend_receiver: &Receiver<Result<Arc<LlamaBackend>, String>>,
    role: &str,
) -> Result<LoadedModel, String> {
    let configured_path = PathBuf::from(&endpoint.path);
    let path = resolve_model_path(&endpoint.path)
        .ok_or_else(|| format!("{} not found", configured_path.display()))?;
    let backend = backend_receiver
        .recv()
        .map_err(|_| "Embedded llama.cpp backend worker stopped unexpectedly.".to_owned())?
        .map_err(|error| error)?;

    let gpu_supported = backend.supports_gpu_offload();
    if !gpu_supported {
        let reason = if cfg!(feature = "vulkan") {
            "No compatible Vulkan GPU backend is available"
        } else {
            "This build has no Vulkan GPU backend"
        };
        logger::log_info(&format!(
            "{reason}; loading embedded {role} model on CPU/RAM."
        ));
    }
    let (model, _, gpu_failure) = load_with_gpu_fallback(gpu_supported, |device| {
        load_model_on_device(Arc::clone(&backend), &path, role, device)
    })?;
    if let Some(reason) = gpu_failure {
        logger::log_error(&format!(
            "Embedded {role} GPU/Vulkan load failed; CPU/RAM retry succeeded: {reason}"
        ));
    }
    Ok(model)
}

fn load_with_gpu_fallback<T>(
    gpu_supported: bool,
    mut load: impl FnMut(AiDevice) -> Result<T, String>,
) -> Result<(T, AiDevice, Option<String>), String> {
    if !gpu_supported {
        return load(AiDevice::CpuRam).map(|model| (model, AiDevice::CpuRam, None));
    }

    match load(AiDevice::GpuVulkan) {
        Ok(model) => Ok((model, AiDevice::GpuVulkan, None)),
        Err(gpu_error) => load(AiDevice::CpuRam)
            .map(|model| (model, AiDevice::CpuRam, Some(gpu_error.clone())))
            .map_err(|cpu_error| {
                format!("GPU/Vulkan load failed: {gpu_error}; CPU/RAM fallback failed: {cpu_error}")
            }),
    }
}

fn load_model_on_device(
    backend: Arc<LlamaBackend>,
    path: &std::path::Path,
    role: &str,
    device: AiDevice,
) -> Result<LoadedModel, String> {
    let model_params = model_params_for_device(device);
    let gpu_layer_setting = match device {
        AiDevice::GpuVulkan => "all",
        AiDevice::CpuRam => "0",
    };
    let started = Instant::now();
    logger::log_info(&format!(
        "Loading embedded {role} model on {} (n_gpu_layers={gpu_layer_setting}) from {}.",
        device.label(),
        path.display()
    ));
    let model = LlamaModel::load_from_file(&backend, path, &model_params)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    let model_size = match std::fs::metadata(path) {
        Ok(metadata) => format!("{} bytes", metadata.len()),
        Err(error) => {
            logger::log_error(&format!(
                "Could not read embedded {role} model file metadata: {error}"
            ));
            "size unavailable".to_owned()
        }
    };
    logger::log_info(&format!(
        "Embedded {role} model loaded on {} from {} ({model_size}) in {:.1} ms.",
        device.label(),
        path.display(),
        started.elapsed().as_secs_f64() * 1_000.0
    ));
    Ok(LoadedModel {
        model,
        backend,
        path: path.to_owned(),
        device,
    })
}

fn model_params_for_device(device: AiDevice) -> LlamaModelParams {
    match device {
        AiDevice::GpuVulkan => LlamaModelParams::default().with_n_gpu_layers(GPU_LAYER_COUNT_ALL),
        AiDevice::CpuRam => LlamaModelParams::default().with_n_gpu_layers(0),
    }
}

fn resolve_model_path(configured_path: &str) -> Option<PathBuf> {
    let path = PathBuf::from(configured_path);
    if path.is_absolute() {
        return path.is_file().then_some(path);
    }

    let mut roots = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(parent) = executable.parent() {
            roots.push(parent.to_owned());
        }
    }
    if let Ok(current_dir) = std::env::current_dir() {
        roots.push(current_dir);
    }
    roots
        .into_iter()
        .map(|root| root.join(&path))
        .find(|candidate| candidate.is_file())
}

fn process_advisor_job(
    job: &AdvisorJob,
    loaded: &mut Option<LoadedModel>,
    load_failure: Option<&str>,
    shutdown: &AtomicBool,
    model_load_lock: &Mutex<()>,
) -> AiResponse {
    let Some(loaded) = loaded.as_mut() else {
        return AiResponse::Advisor {
            text: job.fallback.clone(),
            status: AiStatus::Offline(format!(
                "{}; using offline strategy rules.",
                load_failure.unwrap_or("Advisor model did not load")
            )),
        };
    };
    match generate_with_cpu_fallback(loaded, &job.prompt, shutdown, model_load_lock, "advisor") {
        Ok(text) => AiResponse::Advisor {
            text,
            status: AiStatus::Live(loaded.device),
        },
        Err(reason) => AiResponse::Advisor {
            text: job.fallback.clone(),
            status: AiStatus::Offline(format!("In-process inference failed: {reason}")),
        },
    }
}

fn process_rival_job(
    job: &RivalJob,
    loaded: &mut Option<LoadedModel>,
    _load_failure: Option<&str>,
    shutdown: &AtomicBool,
    model_load_lock: &Mutex<()>,
) -> AiResponse {
    let text = match loaded.as_mut() {
        Some(loaded) => {
            match generate_with_cpu_fallback(
                loaded,
                &job.prompt,
                shutdown,
                model_load_lock,
                "rivals",
            ) {
                Ok(text) => text,
                Err(error) => {
                    logger::log_error(&format!(
                        "Rival inference failed on {}: {error}; using the offline quote template.",
                        loaded.device.label()
                    ));
                    job.fallback.clone()
                }
            }
        }
        None => job.fallback.clone(),
    };
    AiResponse::RivalQuote {
        rival_index: job.index,
        text,
    }
}

fn generate_with_cpu_fallback(
    loaded: &mut LoadedModel,
    prompt: &str,
    shutdown: &AtomicBool,
    model_load_lock: &Mutex<()>,
    role: &str,
) -> Result<String, String> {
    match generate_completion(&loaded.model, &loaded.backend, prompt, shutdown) {
        Ok(text) => Ok(text),
        Err(gpu_error) if loaded.device == AiDevice::GpuVulkan => {
            logger::log_error(&format!(
                "Embedded {role} GPU/Vulkan inference failed; reloading on CPU/RAM: {gpu_error}"
            ));
            let cpu_model = model_load_lock
                .lock()
                .map_err(|_| "Embedded model-load lock is poisoned.".to_owned())
                .and_then(|_guard| {
                    load_model_on_device(
                        Arc::clone(&loaded.backend),
                        &loaded.path,
                        role,
                        AiDevice::CpuRam,
                    )
                })
                .map_err(|cpu_error| {
                    format!(
                        "GPU/Vulkan inference failed: {gpu_error}; CPU/RAM reload failed: {cpu_error}"
                    )
                })?;
            *loaded = cpu_model;
            generate_completion(&loaded.model, &loaded.backend, prompt, shutdown)
                .map_err(|cpu_error| {
                    format!(
                        "GPU/Vulkan inference failed: {gpu_error}; CPU/RAM inference failed: {cpu_error}"
                    )
                })
        }
        Err(error) => Err(error),
    }
}

fn generate_completion(
    model: &LlamaModel,
    backend: &LlamaBackend,
    prompt: &str,
    shutdown: &AtomicBool,
) -> Result<String, String> {
    let template = match model.chat_template(None) {
        Ok(template) => template,
        Err(_) => LlamaChatTemplate::new("chatml")
            .map_err(|error| format!("Could not select a model chat template: {error}"))?,
    };
    let message = LlamaChatMessage::new("user".to_owned(), prompt.to_owned())
        .map_err(|error| format!("Could not prepare the model prompt: {error}"))?;
    let prompt = model
        .apply_chat_template(&template, &[message], true)
        .map_err(|error| format!("Could not format the model prompt: {error}"))?;
    let vocab = model.vocab();
    let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
    if tokens.is_empty() {
        return Err("The model produced an empty tokenized prompt.".to_owned());
    }

    let context_params =
        LlamaContextParams::default().with_n_ctx(NonZeroU32::new(MODEL_CONTEXT_TOKENS));
    let mut context = model
        .new_context(backend, context_params)
        .map_err(|error| format!("Could not create inference context: {error}"))?;
    if tokens.len().saturating_add(MAX_GENERATION_TOKENS) >= context.n_ctx() as usize {
        return Err("The compact AI prompt exceeds the configured context window.".to_owned());
    }

    let mut batch = LlamaBatch::new(tokens.len(), 1);
    batch
        .add_sequence(&tokens, 0, false)
        .map_err(|error| format!("Could not batch prompt tokens: {error}"))?;
    context
        .decode(&mut batch)
        .map_err(|error| format!("Could not evaluate prompt tokens: {error}"))?;

    let mut sampler = LlamaSampler::greedy();
    let mut generated = Vec::with_capacity(MAX_GENERATION_TOKENS);
    for token_index in 0..MAX_GENERATION_TOKENS {
        if shutdown.load(Ordering::Acquire) {
            break;
        }
        let token = sampler.sample(&context, batch.n_tokens() - 1);
        sampler.accept(token);
        if vocab.is_eog(token) {
            break;
        }
        generated.push(token);
        batch.clear();
        let position = tokens
            .len()
            .checked_add(token_index)
            .and_then(|position| i32::try_from(position).ok())
            .ok_or_else(|| "Generated token position exceeded the model limit.".to_owned())?;
        batch
            .add(token, position, &[0], true)
            .map_err(|error| format!("Could not batch generated token: {error}"))?;
        context
            .decode(&mut batch)
            .map_err(|error| format!("Could not evaluate generated token: {error}"))?;
    }
    let text = String::from_utf8_lossy(&vocab.detokenize(&generated, true, true))
        .trim()
        .to_owned();
    if text.is_empty() {
        return Err("The model returned no assistant text.".to_owned());
    }
    Ok(text)
}

fn role_name(role: AiModelRole) -> &'static str {
    match role {
        AiModelRole::Advisor => "advisor",
        AiModelRole::Rivals => "rivals",
    }
}

pub fn rule_based_advisor(credits: f64, hottest_temperature_c: f32, cooling_load: f32) -> String {
    if hottest_temperature_c >= 85.0 {
        "Thermal alert: reduce overclocking or add cooling before a rack trips.".to_owned()
    } else if cooling_load >= 0.8 {
        "Cooling headroom is tight. Add cooling capacity before expanding compute.".to_owned()
    } else if credits < 5_000.0 {
        "Protect cash flow: prioritize reliable inference contracts before buying hardware."
            .to_owned()
    } else {
        "Your thermal headroom is healthy. Expand compute only where power and demand support it."
            .to_owned()
    }
}

pub fn rival_template_quote(name: &str, strategy: &str) -> String {
    let line = match strategy {
        "Eco" => "Every watt we save is another model we can serve.",
        "Open-Source" => "The best infrastructure is the one everyone can build on.",
        "Safety-First" => "Reliability and safety are our most important benchmarks.",
        "Enterprise" => "Our customers expect capacity and uptime without compromise.",
        _ => "We are scaling faster than the market can keep up.",
    };
    format!("{name}: “{line}”")
}

#[cfg(test)]
mod tests {
    use super::{
        load_with_gpu_fallback, model_params_for_device, process_advisor_job, process_rival_job,
        rival_template_quote, rule_based_advisor, AdvisorJob, AiDevice, AiResponse, AiStatus,
        RivalJob, RIVAL_QUEUE_CAPACITY,
    };
    use std::sync::{
        atomic::AtomicBool,
        mpsc::{self, TrySendError},
        Mutex,
    };

    #[test]
    fn offline_advisor_uses_thermal_power_and_cash_rules() {
        assert!(rule_based_advisor(10_000.0, 86.0, 0.2).contains("Thermal alert"));
        assert!(rule_based_advisor(10_000.0, 70.0, 0.9).contains("Cooling headroom"));
        assert!(rule_based_advisor(100.0, 70.0, 0.2).contains("Protect cash flow"));
    }

    #[test]
    fn rival_quotes_have_strategy_specific_offline_templates() {
        assert!(rival_template_quote("Helios", "Eco").contains("Every watt"));
        assert!(rival_template_quote("Helios", "Enterprise").contains("uptime"));
    }

    #[test]
    fn rival_job_returns_its_template_when_model_is_unavailable() {
        let job = RivalJob {
            index: 4,
            prompt: "Write a quote.".to_owned(),
            fallback: "Offline rival quote.".to_owned(),
        };
        let mut loaded = None;
        let model_load_lock = Mutex::new(());
        assert_eq!(
            process_rival_job(
                &job,
                &mut loaded,
                Some("rivals.gguf missing"),
                &AtomicBool::new(false),
                &model_load_lock
            ),
            AiResponse::RivalQuote {
                rival_index: 4,
                text: "Offline rival quote.".to_owned(),
            }
        );
    }

    #[test]
    fn advisor_job_returns_fallback_when_model_is_unavailable() {
        let job = AdvisorJob {
            prompt: "How should I expand?".to_owned(),
            fallback: "Offline recommendation.".to_owned(),
        };
        let mut loaded = None;
        let model_load_lock = Mutex::new(());
        let response = process_advisor_job(
            &job,
            &mut loaded,
            Some("advisor.gguf missing"),
            &AtomicBool::new(false),
            &model_load_lock,
        );
        assert_eq!(
            response,
            super::AiResponse::Advisor {
                text: "Offline recommendation.".to_owned(),
                status: AiStatus::Offline(
                    "advisor.gguf missing; using offline strategy rules.".to_owned()
                ),
            }
        );
    }

    #[test]
    fn gpu_uses_all_layers_and_cpu_fallback_uses_none() {
        assert_eq!(
            model_params_for_device(AiDevice::GpuVulkan).n_gpu_layers(),
            i32::MAX
        );
        assert_eq!(model_params_for_device(AiDevice::CpuRam).n_gpu_layers(), 0);
        assert_eq!(AiDevice::GpuVulkan.label(), "GPU/Vulkan");
        assert_eq!(AiDevice::CpuRam.label(), "CPU/RAM");
    }

    #[test]
    fn unsupported_or_failed_gpu_loads_fall_back_to_cpu() {
        let mut attempts = Vec::new();
        let (loaded, device, gpu_error) = load_with_gpu_fallback(true, |device| {
            attempts.push(device);
            match device {
                AiDevice::GpuVulkan => Err("VRAM allocation failed".to_owned()),
                AiDevice::CpuRam => Ok("CPU model"),
            }
        })
        .expect("CPU fallback should load");
        assert_eq!(loaded, "CPU model");
        assert_eq!(device, AiDevice::CpuRam);
        assert_eq!(gpu_error.as_deref(), Some("VRAM allocation failed"));
        assert_eq!(attempts, [AiDevice::GpuVulkan, AiDevice::CpuRam]);

        let mut attempts = Vec::new();
        let (_, device, gpu_error) = load_with_gpu_fallback(false, |device| {
            attempts.push(device);
            Ok("CPU model")
        })
        .expect("unsupported GPU should load on CPU");
        assert_eq!(device, AiDevice::CpuRam);
        assert!(gpu_error.is_none());
        assert_eq!(attempts, [AiDevice::CpuRam]);
    }

    #[test]
    fn rival_inference_queue_accepts_three_waiting_jobs_without_blocking() {
        let (sender, _receiver) = mpsc::sync_channel(RIVAL_QUEUE_CAPACITY);
        sender.try_send(0).expect("first queued job");
        sender.try_send(1).expect("second queued job");
        sender.try_send(2).expect("third queued job");
        assert!(matches!(sender.try_send(3), Err(TrySendError::Full(3))));
    }
}
