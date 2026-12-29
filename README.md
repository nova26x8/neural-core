# NEURAL CORE

NEURAL CORE is an ambitious work-in-progress tycoon game about building an AI computing empire across a 3D globe. Build data centers on real land, balance power and cooling, train frontier models, compete for contracts, and expand a global network.

This is my current best attempt at the idea, made with help from free GitHub AI tools. It is not a finished or perfect game, and I am still learning. If you spot bugs, have ideas, or can make any part better, feedback and contributions are very welcome.

## Help improve it

- Try the game and report bugs or confusing behavior in [GitHub Issues](https://github.com/nova26x8/neural-core/issues).
- Suggest gameplay, UI, performance, accessibility, or documentation improvements.
- Submit a pull request with a focused change and a short explanation of how you tested it.
- You do not need to work on AI to help: Rust, graphics, simulation balance, testing, and writing are all useful.
- AI-assisted contributions are welcome too. Feel free to use AI tools to brainstorm, investigate bugs, or help build improvements; please review and test the result and describe what you changed.

Please do not upload proprietary model weights, save files, logs, or packaged builds in issues or pull requests. The large GGUF models are optional and are not included in this repository.

## Current direction

- A playable, high-contrast global data-center tycoon with a procedural 3D Earth.
- Engineering-focused simulation: compute, electricity, heat, cooling, contracts, and rivals.
- A Frontier Lab where models combine capabilities and synergies.
- Optional local AI Advisor and rival dialogue using user-provided GGUF models, with offline fallbacks.
- A stable Windows desktop build first; polish, balancing, and broader testing remain ongoing.

The project is licensed under the MIT License; see [LICENSE](LICENSE).

## Globe renderer

The globe is rendered through the existing DX12 → Vulkan → OpenGL backend fallback. Static sphere, coastline, 2,400+ city-light, and 64-satellite buffers (with two trail sprites per satellite) are generated once and uploaded to the GPU. City lights and satellites each use an instanced draw; cable packets and hub sparks share a compact dynamic instance buffer. Fiber colors transition from blue through cyan to violet as traffic rises. Hub pylons, tier collars, weather rings, cables, and cloud/aurora geometry are updated from simulation state.

The scene uses a `Depth32Float` depth buffer and an `Rgba16Float` HDR color target. Ocean and land surfaces use a WGSL GGX/Fresnel lighting pass, followed by procedural clouds, orbital traffic, and the additive atmosphere shell. Post-processing extracts bright emissives, runs horizontal and vertical Gaussian bloom passes, and composites with ACES tone mapping, a subtle OLED grade, and dithering. The final shader checks the swapchain format: sRGB surfaces use hardware transfer, while non-sRGB output is explicitly encoded. Egui is drawn after tone mapping so text remains sharp.

The render-scale setting applies to the 3D scene and bloom buffers; UI remains at display resolution. Requested DLSS quality modes use the spatial render-scale fallback when Streamline is unavailable. Screenshot capture saves the HUD-free, tone-mapped scene as a PNG under `screenshots/`.

Atmosphere, bloom, and star density are adjustable from Graphics Settings and persisted in `config.toml`; Reduce Motion freezes nonessential globe motion and camera easing. City lights include metropolitan clusters and use smaller, warmer Gaussian sprites. Atmospheric scattering fades at the limb, aurorae are narrow polar curtains, and land/coast contrast remains visible on the night side. The sidebar, top-bar controls, and company marks are drawn with egui vector primitives rather than font-dependent symbols.

The HUD groups large currency values and uses compact K/M/B suffixes. An offline-progress card takes priority over onboarding, and tutorial steps resume after the claim action. Map badges nudge around nearby labels, owned hubs have a bottom quick-jump strip, and transient alerts use a four-item color-coded toast stack. Press `Ctrl+K` to search hubs, technologies, models, and rivals.

## Globe placement and reports

In the command center, right-click any visible point on the globe to open a site menu. It shows the picked coordinates and why the site is valid or rejected; **Build Here** uses the same land, spacing, cash, and corporation-cap checks as placement mode. Right-drag continues to tilt the globe and does not open the menu. The **Build Data Center** mode also supports left-click placement; press `Esc` to cancel. Weekly Board Reports are centered below the top bar, away from the bottom-right notification stack.

## Optional embedded AI models

The in-process `llama-cpp-2` runtime is linked into `NEURAL_CORE.exe`; no server executable, localhost endpoint, or external process is used. Vulkan GPU offload is attempted first with all model layers, and a failed Vulkan/VRAM model or inference allocation reloads that model on CPU/RAM with `n_gpu_layers=0`. Builds without Vulkan support use CPU/RAM directly. The Main Menu shows Advisor and rival model status and opens the Advisor chat; choose **CONTINUE** or **NEW EMPIRE** to enter the command center, where the HUD exposes network, rival, and placement controls. Put the GGUF weights at the model paths in `config.toml`:

For packaged builds, settings, save slots, mods, screenshots, and relative model paths resolve beside the executable, independent of the process working directory. `cargo run` uses the workspace directory when running from the project root.

| Role | Model file in `models\` | Expected model | Runtime |
| --- | --- | --- | --- |
| Advisor | `advisor.gguf` | `Qwen3-1.7B-Q4_K_M.gguf` (about 1.11 GB) | In-process Vulkan GPU, with CPU/RAM fallback |
| Rivals | `rivals.gguf` | `Qwen2.5-3B-Q4_K_M.gguf` (about 1.93 GB) | In-process Vulkan GPU, with CPU/RAM fallback |

Obtain the GGUF files from a trusted model publisher and place them in `models\` with these filenames. The advisor and rival models load on dedicated background workers, and each request uses a fresh context with a compact JSON snapshot rather than conversation history. The ten rivals share one FIFO inference queue with at most three waiting requests. The Advisor panel reports **LIVE GPU/Vulkan** or **LIVE CPU/RAM** after a successful load; a missing or invalid model falls back to the offline strategy advisor or rival quote templates. Model load outcomes, selected devices, fallback reasons, and timings are recorded in `neural_core.log` beside the executable. Model weights are not downloaded or embedded in the executable.

The default Cargo feature is `cpu-only`, so a Vulkan SDK is not required for a normal build. To compile GPU offload explicitly, use `cargo build --release --workspace --no-default-features --features vulkan`; this requires the Rust toolchain, Visual Studio C++ Build Tools, LLVM/Clang with `LIBCLANG_PATH`, CMake, Ninja, and the Vulkan SDK (`VULKAN_SDK`). The packaging script automatically selects Vulkan when it finds a usable SDK and otherwise builds the CPU-only fallback. Packaged GPU builds require a Vulkan-capable runtime/driver, not the SDK; at runtime an unavailable Vulkan backend or failed GPU/VRAM allocation falls back to CPU/RAM.

## Frontier Lab capabilities

Custom models can combine Text, Vision, Audio, Code, Reasoning, Robotics, and Scientific capabilities. At least one stays selected. Two or three capabilities are automatically classified as **Multimodal**; four or more are **Frontier Omni**. Training cost multiplies the existing single-capability baseline by `1 + 0.45(k-1) + 0.10(k-1)^1.5`; effective training time uses `1 + 0.35(k-1) + 0.08(k-1)^1.4` and the displayed wall-clock estimate divides by the selected idle-compute allocation.

Capability combinations activate these bonuses:

- **Agentic Architect** (Code + Reasoning): +15% power, +10% enterprise value.
- **Embodied AI** (Vision + Robotics): +15% power, +12% infrastructure/hardware valuation.
- **Omni-Modal** (Text + Vision + Audio): +20% power, +10% hosted-market demand.
- **Discovery Engine** (Reasoning + Scientific): +18% power, +18% research speed.

Additional capabilities also raise power. These improvements feed through to hosted inference revenue, network TPS, valuation, and market-contract compute qualification. Capability lists are saved on the model draft/record; older saves that only contain a single `archetype` migrate to the corresponding capability, with legacy Multimodal mapped to Text + Vision + Audio.

## Build and verify

From this directory:

```powershell
cargo check --workspace
cargo test --workspace
cargo build --release --workspace
```

Use `cargo run --release -- --smoke-test` to initialize the renderer, exercise Main Menu and gameplay HUD rendering (including the Advisor, placement mode, and globe site menu), draw six frames, and exit with a nonzero status if startup or rendering fails. The normal backend fallback remains enabled. On Windows, `.\scripts\package-release.ps1` builds and stages `NEURAL_CORE.exe` (and a synchronized `neural-core.exe` alias), README, config, and generated icon under `dist\NEURAL_CORE`. Packaging updates individual files without deleting the existing `models\` directory. You can smoke-test the staged executable with `.\dist\NEURAL_CORE\NEURAL_CORE.exe --smoke-test`; when model files are present, it also exercises in-process model loading.

WGSL parsing/validation, sphere winding, Natural Earth mesh generation, metropolitan/city and satellite instance counts, traffic-responsive cable colors, reduced-motion camera behavior, visual-setting normalization, HUD formatting, modal ordering, badge placement, command-palette state, and toast lifetimes are covered by the workspace tests.
