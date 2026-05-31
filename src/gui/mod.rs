// ---------------------------------------------------------------------------
// Sub-module declarations
// ---------------------------------------------------------------------------

mod actions;
pub(super) mod ansi;
mod backends_ui;
mod background;
mod console_ui;
mod mcp_ui;
mod models_ui;
mod proxy_ui;
mod settings_ui;
mod setup_ui;

// Bring background thread launchers into this module's namespace so update()
// can call them as plain functions without a module prefix.
use background::{
    start_app_log_forwarder, start_hf_popular_fetch, start_lmstudio_scan, start_log_tail,
    start_mcp_discovery, start_model_tags_fetch, start_popular_fetch, start_startup_checks,
    start_status_polling, start_update_check,
};

// ---------------------------------------------------------------------------
// Imports
// ---------------------------------------------------------------------------

use crate::config::{AppConfig, BackendType};
use crate::console::ConsolePane;
use crate::{gpu, ollama, setup, stats};
use egui::{Align, Color32, Layout, RichText};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) const OLLAMA_DEFAULT_BASE: &str = "http://localhost:11434";

// ---------------------------------------------------------------------------
// Shared enums (pub(crate) so child modules can import them)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LogLevel {
    All,
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum McpTransport {
    Http,
    Stdio,
}

/// Which tab is active in the Settings window.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SettingsTab {
    Components,
    Server,
    BackendModels,
    Advanced,
}

/// Tracks the state of the one-click PostgreSQL setup flow.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PgSetupState {
    Idle,
    Working(String),
    PostgresFound,
    Ready(String),
    Failed(String),
}

// ---------------------------------------------------------------------------
// State types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ModelStatus {
    Unknown,
    Available,
    NotFound,
    Pulling { fraction: f32, text: String },
    PullError(String),
    Deleting,
}

/// A queued or in-flight model download request.
#[derive(Debug, Clone)]
pub struct PullRequest {
    pub model_name: String,
    pub ollama_tag: String,
    pub ollama_base: String,
}

/// Request to download a split GGUF and configure a llama.cpp backend entry.
#[derive(Debug, Clone)]
pub struct SplitPullRequest {
    /// HuggingFace model ID, e.g. `"unsloth/Qwen3-Coder-Next-GGUF"`.
    pub model_id: String,
    pub group: ollama::HfFileSplit,
}

/// Online/latency status for a non-Ollama backend server, polled each cycle.
#[derive(Debug, Clone, Default)]
pub(crate) struct BackendHealth {
    pub online: bool,
    /// Round-trip time of the last successful ping, or `None` if offline.
    /// Reserved for future latency display in the backend health indicator.
    #[allow(dead_code)]
    pub latency_ms: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ModelUiState {
    pub name: String,
    pub ollama_model: String,
    pub description: String,
    pub ollama_base: String,
    pub size_hint: String,
    /// Routing backend — controls which actions are available in the card.
    pub backend: BackendType,
    pub status: ModelStatus,
    /// Disk size in bytes from /api/tags; 0 = not yet known.
    pub size_bytes: u64,
    /// Local manifest digest from /api/tags; empty = not yet known.
    pub digest: String,
    /// None = not yet checked; Some(true) = update available; Some(false) = up to date.
    pub update_available: Option<bool>,
    /// True once a remote digest check has been started for this model.
    pub update_check_started: bool,
    /// Available size tags for this model family fetched from the Ollama registry.
    /// Always `None` for non-Ollama backends (no registry to query).
    pub available_tags: Option<Vec<String>>,
    pub tags_loading: bool,
}

#[derive(Debug, Clone)]
pub struct SearchResultEntry {
    pub model: ollama::RegistryModel,
    pub tags: Option<Vec<String>>,
    pub tags_loading: bool,
    /// None = not yet checked; Some(true) = manifest exists; Some(false) = 404 (not published).
    pub registry_available: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct HfResultEntry {
    pub model: ollama::HfModel,
    pub files: Option<Vec<ollama::HfFile>>,
    /// Split-shard groups (llama.cpp only); populated alongside `files`.
    pub split_groups: Option<Vec<ollama::HfFileSplit>>,
    pub files_loading: bool,
}

#[derive(Debug)]
pub struct GuiState {
    pub litellm_pid_alive: bool,
    pub litellm_api_ok: bool,
    pub litellm_starting: bool,
    pub litellm_stopping: bool,
    pub setup_ready: bool,
    pub setup_in_progress: bool,
    pub ollama_online: bool,
    pub models: Vec<ModelUiState>,
    pub proxy_host: String,
    pub proxy_port: u16,
    // GPU / loaded models (updated every poll cycle)
    pub gpu_info: Option<gpu::GpuInfo>,
    pub ollama_loaded: Vec<ollama::LoadedModel>,
    // CPU usage (0.0–1.0), updated every poll cycle via sysinfo
    pub cpu_usage: f32,
    // Registry search
    pub search_query_buf: String,
    pub search_trigger: bool,
    pub search_results: Vec<SearchResultEntry>,
    pub search_busy: bool,
    pub search_error: Option<String>,
    // Popular models (pre-fetched at startup)
    pub popular_results: Vec<SearchResultEntry>,
    pub popular_loaded: bool,
    // Download queue
    pub pull_queue: VecDeque<PullRequest>,
    pub active_pull_name: Option<String>,
    /// Cancel flag wired to the currently-running pull thread.
    pub active_cancel: Option<Arc<AtomicBool>>,
    // Deferred actions processed in update()
    pub pending_add: Option<(String, String)>, // (model_name, tag)
    pub pending_unload: Option<String>,        // ollama_model string
    pub pending_switch: Option<(String, String, String)>, // (display_name, old_model, new_model)
    pub pending_cpu_warning: Option<(String, String)>, // (model_name, tag) → opens modal
    pub pending_remove: Option<String>,        // display_name → remove from config
    pub pending_remove_mcp: Option<String>,    // mcp server name → remove from config
    pub pending_split_download: Option<SplitPullRequest>, // split GGUF download request
    // MCP server management
    /// Copy of AppConfig.mcp_servers — kept in sync on every add/remove so
    /// poll_once can read it without needing access to AppConfig.
    pub mcp_configs: Vec<crate::config::McpServerConfig>,
    /// Health status per server name, updated every poll cycle.
    pub mcp_health: std::collections::HashMap<String, crate::mcp::McpHealthStatus>,
    /// Servers discovered on disk but not yet registered in the config.
    pub discovered_mcp: Vec<crate::mcp::McpDiscovery>,
    // HuggingFace Hub
    pub hf_search_query: String,
    pub hf_search_trigger: bool,
    pub hf_search_results: Vec<HfResultEntry>,
    pub hf_search_busy: bool,
    pub hf_search_error: Option<String>,
    pub hf_popular: Vec<HfResultEntry>,
    pub hf_popular_loaded: bool,
    // Admin UI health (true = GET /ui returned 200 on the last poll)
    pub admin_ui_healthy: bool,
    // Unified embedded console (setup output + LiteLLM log lines)
    pub console: ConsolePane,
    // Per-model request stats (updated by log-tail thread from SQLite)
    pub model_stats: HashMap<String, stats::ModelStats>,
    // Ollama error banner (set when a known error pattern is detected in the log)
    pub ollama_error_banner: Option<String>,
    // Install health: set by the startup component check background thread
    pub install_health: Option<setup::ComponentStatus>,
    // True once the user has dismissed the repair banner this session
    pub repair_dismissed: bool,
    // Non-Ollama backend health — keyed by api_base URL, polled each cycle
    pub backend_health: HashMap<String, BackendHealth>,
    // LM Studio models discovered on disk (populated once at startup)
    pub lmstudio_models: Vec<crate::backends::LmStudioModel>,
    pub lmstudio_scan_done: bool,
    pub pg_setup: PgSetupState,
    /// Rolling 60-sample VRAM usage history (fraction 0.0–1.0), oldest first.
    /// Populated every poll cycle when a GPU is detected.
    pub vram_history: VecDeque<f32>,
    /// Rolling 60-sample CPU usage history (fraction 0.0–1.0), oldest first.
    pub cpu_history: VecDeque<f32>,
    /// PIDs of running llama-server child processes, keyed by model display name.
    pub llama_pids: HashMap<String, u32>,
    /// True while a llama-server install is in progress.
    pub llama_installing: bool,
    /// Available update, set by the background update check at startup.
    pub update_info: Option<crate::updater::UpdateInfo>,
    /// True while an update binary is being downloaded.
    pub update_downloading: bool,
    /// True when a staged binary is ready to be applied.
    pub update_staged: bool,
    /// Download error, if any.
    pub update_error: Option<String>,
}

impl GuiState {
    fn from_config(cfg: &AppConfig) -> Self {
        let models = cfg
            .models
            .iter()
            .map(|m| {
                let is_ollama = m.backend.is_ollama();
                ModelUiState {
                    name: m.name.clone(),
                    ollama_model: m.ollama_model.clone(),
                    description: m.description.clone(),
                    ollama_base: m.ollama_base.clone(),
                    size_hint: m.size_hint.clone(),
                    backend: m.backend.clone(),
                    // Non-Ollama models start as Available (health is checked separately).
                    // Ollama models start as Unknown until the status poll runs.
                    status: if is_ollama {
                        ModelStatus::Unknown
                    } else {
                        ModelStatus::Available
                    },
                    size_bytes: 0,
                    digest: String::new(),
                    update_available: None,
                    update_check_started: false,
                    // Non-Ollama backends have no registry tags to fetch.
                    available_tags: if is_ollama { None } else { Some(Vec::new()) },
                    tags_loading: is_ollama,
                }
            })
            .collect();

        Self {
            litellm_pid_alive: false,
            litellm_api_ok: false,
            litellm_starting: false,
            litellm_stopping: false,
            setup_ready: setup::is_ready(),
            setup_in_progress: false,
            ollama_online: false,
            models,
            proxy_host: cfg.server.host.clone(),
            proxy_port: cfg.server.port,
            mcp_configs: cfg.mcp_servers.clone(),
            gpu_info: None,
            ollama_loaded: Vec::new(),
            cpu_usage: 0.0,
            pull_queue: VecDeque::new(),
            active_pull_name: None,
            active_cancel: None,
            search_query_buf: String::new(),
            search_trigger: false,
            search_results: Vec::new(),
            search_busy: false,
            search_error: None,
            popular_results: Vec::new(),
            popular_loaded: false,
            pending_add: None,
            pending_unload: None,
            pending_switch: None,
            pending_cpu_warning: None,
            pending_remove: None,
            pending_remove_mcp: None,
            pending_split_download: None,
            mcp_health: std::collections::HashMap::new(),
            discovered_mcp: Vec::new(),
            hf_search_query: String::new(),
            hf_search_trigger: false,
            hf_search_results: Vec::new(),
            hf_search_busy: false,
            hf_search_error: None,
            hf_popular: Vec::new(),
            hf_popular_loaded: false,
            admin_ui_healthy: false,
            console: ConsolePane::new(),
            model_stats: HashMap::new(),
            ollama_error_banner: None,
            install_health: None,
            repair_dismissed: false,
            backend_health: HashMap::new(),
            lmstudio_models: Vec::new(),
            lmstudio_scan_done: false,
            pg_setup: PgSetupState::Idle,
            vram_history: VecDeque::new(),
            cpu_history: VecDeque::new(),
            llama_pids: HashMap::new(),
            llama_installing: false,
            update_info: None,
            update_downloading: false,
            update_staged: crate::updater::has_staged_update(),
            update_error: None,
        }
    }
}

// ---------------------------------------------------------------------------
// App struct
// ---------------------------------------------------------------------------

pub struct LLMManagerApp {
    pub(super) state: Arc<Mutex<GuiState>>,
    pub(super) config: AppConfig,
    polling_started: bool,
    popular_fetch_started: bool,
    model_tags_fetch_started: bool,
    hf_popular_fetch_started: bool,
    startup_checks_started: bool,
    pub(super) db_url: String,
    /// Model pending CPU-only confirmation: (model_name, tag)
    pub(super) cpu_warning_modal: Option<(String, String)>,
    // MCP server add-form state
    pub(super) mcp_new_name: String,
    pub(super) mcp_new_transport: McpTransport,
    pub(super) mcp_new_url: String,
    pub(super) mcp_new_command: String,
    pub(super) mcp_new_args: String,
    pub(super) mcp_add_error: Option<String>,
    // Settings window
    pub(super) show_settings: bool,
    pub(super) settings_tab: SettingsTab,
    // API key display (shared between proxy controls and Settings window)
    pub(super) key_revealed: bool,
    // Console panel UI state
    pub(super) log_level_filter: LogLevel,
    pub(super) log_model_filter: String,
    pub(super) console_input: String,
    // Console panel height — owned by us; the panel uses min_height==max_height
    // so egui never auto-sizes it.  A drag strip drawn at the top of the panel
    // content acts as the resize handle and updates this field directly.
    pub(super) console_panel_height: f32,
    // Right-side models panel width — same ownership pattern as console height.
    pub(super) models_panel_width: f32,
    // Console smart-scroll state
    pub(super) console_at_bottom: bool,
    pub(super) console_prev_line_count: usize,
    pub(super) console_unread_count: usize,
    pub(super) console_scroll_to_bottom: bool,
    // Console input history (up/down arrow navigation)
    pub(super) console_history: Vec<String>,
    pub(super) console_history_idx: Option<usize>,
    log_tail_started: bool,
    // "Add Backend Model" form state
    pub(super) add_backend_name: String,
    pub(super) add_backend_model: String,
    pub(super) add_backend_url: String,
    pub(super) add_backend_type: BackendType,
    pub(super) add_backend_key: String,
    pub(super) add_backend_error: Option<String>,
    lmstudio_scan_started: bool,
    mcp_discover_started: bool,
    update_check_started: bool,
    /// System tray icon and menu (None on Linux or when tray creation fails).
    pub(super) tray: Option<crate::tray::TrayState>,
}

impl LLMManagerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        config: AppConfig,
        log_rx: std::sync::mpsc::Receiver<String>,
    ) -> Self {
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        cc.egui_ctx.set_style(style);

        let state = Arc::new(Mutex::new(GuiState::from_config(&config)));
        state.lock().unwrap().gpu_info = gpu::detect();

        start_app_log_forwarder(log_rx, Arc::clone(&state), cc.egui_ctx.clone());

        let db_url = config.server.database_url.clone().unwrap_or_default();

        // Tray icon is created on the main thread (required by macOS).
        let tray = crate::tray::TrayState::new();

        Self {
            state,
            config,
            polling_started: false,
            popular_fetch_started: false,
            model_tags_fetch_started: false,
            hf_popular_fetch_started: false,
            startup_checks_started: false,
            db_url,
            cpu_warning_modal: None,
            mcp_new_name: String::new(),
            mcp_new_transport: McpTransport::Http,
            mcp_new_url: String::new(),
            mcp_new_command: String::new(),
            mcp_new_args: String::new(),
            mcp_add_error: None,
            show_settings: false,
            settings_tab: SettingsTab::Components,
            key_revealed: false,
            log_level_filter: LogLevel::All,
            log_model_filter: String::new(),
            console_input: String::new(),
            console_panel_height: 200.0,
            models_panel_width: 360.0,
            console_at_bottom: true,
            console_prev_line_count: 0,
            console_unread_count: 0,
            console_scroll_to_bottom: false,
            console_history: Vec::new(),
            console_history_idx: None,
            log_tail_started: false,
            add_backend_name: String::new(),
            add_backend_model: String::new(),
            add_backend_url: BackendType::LlamaCpp.default_base(),
            add_backend_type: BackendType::LlamaCpp,
            add_backend_key: String::new(),
            add_backend_error: None,
            lmstudio_scan_started: false,
            mcp_discover_started: false,
            update_check_started: false,
            tray,
        }
    }
}

impl eframe::App for LLMManagerApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.polling_started {
            self.polling_started = true;
            start_status_polling(Arc::clone(&self.state), ctx.clone());
        }
        if !self.popular_fetch_started {
            self.popular_fetch_started = true;
            start_popular_fetch(Arc::clone(&self.state), ctx.clone());
        }
        if !self.model_tags_fetch_started {
            self.model_tags_fetch_started = true;
            start_model_tags_fetch(Arc::clone(&self.state), ctx.clone());
        }
        if !self.hf_popular_fetch_started {
            self.hf_popular_fetch_started = true;
            start_hf_popular_fetch(Arc::clone(&self.state), ctx.clone());
        }
        if !self.log_tail_started {
            self.log_tail_started = true;
            start_log_tail(Arc::clone(&self.state), ctx.clone());
        }
        if !self.startup_checks_started {
            self.startup_checks_started = true;
            start_startup_checks(Arc::clone(&self.state), ctx.clone(), self.config.clone());
        }
        if !self.lmstudio_scan_started {
            self.lmstudio_scan_started = true;
            start_lmstudio_scan(Arc::clone(&self.state), ctx.clone());
        }
        if !self.mcp_discover_started {
            self.mcp_discover_started = true;
            start_mcp_discovery(Arc::clone(&self.state), ctx.clone());
        }
        if !self.update_check_started && self.config.auto_check_updates {
            self.update_check_started = true;
            start_update_check(Arc::clone(&self.state), ctx.clone());
        }

        ctx.request_repaint_after(Duration::from_secs(3));

        // ── Tray icon: poll events + update status ───────────────────────────
        if let Some(tray) = &self.tray {
            let (running, model_count) = {
                let s = self.state.lock().unwrap();
                (s.litellm_api_ok, s.models.len())
            };
            tray.update(running, model_count);
            for action in tray.poll() {
                use crate::tray::TrayAction;
                match action {
                    TrayAction::ShowWindow => {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    }
                    TrayAction::StartProxy => self.do_start(ctx.clone()),
                    TrayAction::StopProxy => self.do_stop(ctx.clone()),
                    TrayAction::RestartProxy => self.do_restart(ctx.clone()),
                    TrayAction::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                }
            }
        }

        // ── Close-to-tray: hide the window instead of quitting ───────────────
        // Only intercept if a tray icon is active — without a tray the user
        // would have no way to get back to the window.
        if self.tray.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }

        // ── Menu bar (outermost top panel) ───────────────────────────────────
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("⚙  Settings…").clicked() {
                        self.show_settings = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });

        // ── Header (title + status + resource bars) ──────────────────────────
        egui::TopBottomPanel::top("header").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new("llm-manager").size(20.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let s = self.state.lock().unwrap();
                    let (color, label) = if s.litellm_starting {
                        (Color32::YELLOW, "Starting…")
                    } else if s.litellm_stopping {
                        (Color32::YELLOW, "Stopping…")
                    } else if s.litellm_api_ok {
                        (Color32::GREEN, "API Ready")
                    } else if s.litellm_pid_alive {
                        (Color32::YELLOW, "Starting up")
                    } else {
                        (Color32::LIGHT_RED, "Stopped")
                    };
                    let ollama_color = if s.ollama_online {
                        Color32::GREEN
                    } else {
                        Color32::LIGHT_RED
                    };
                    let ollama_label = if s.ollama_online {
                        "Ollama — Online"
                    } else {
                        "Ollama — Offline"
                    };

                    ui.horizontal(|ui| {
                        led(ui, ollama_color);
                        ui.label(ollama_label);
                    });
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        led(ui, color);
                        ui.label(format!("LiteLLM — {label}"));
                    });
                });
            });

            // System resource bars + rolling sparklines
            {
                let s = self.state.lock().unwrap();
                let vram_hist: Vec<f64> =
                    s.vram_history.iter().map(|&f| f as f64).collect();
                let cpu_hist: Vec<f64> =
                    s.cpu_history.iter().map(|&f| f as f64).collect();
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if let Some(gpu) = &s.gpu_info {
                        ui.label(
                            RichText::new(&gpu.name)
                                .small()
                                .color(Color32::from_rgb(155, 155, 155)),
                        );
                        draw_vram_bar(ui, gpu, &s.ollama_loaded);
                        draw_sparkline(ui, &vram_hist, 50.0, 14.0);

                        for m in &s.ollama_loaded {
                            ui.label(
                                RichText::new(format!(
                                    "{} ({:.1} GB)",
                                    m.name,
                                    m.size_vram_mb as f32 / 1024.0
                                ))
                                .small()
                                .weak(),
                            );
                        }
                    }

                    // CPU bar + sparkline pinned to the far right
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        draw_cpu_bar(ui, s.cpu_usage);
                        draw_sparkline(ui, &cpu_hist, 50.0, 14.0);
                    });
                });
            }
            ui.add_space(4.0);
        });

        // ── Console bottom panel (always-visible, manually resizable) ────────
        // We own the height in self.console_panel_height and set it with both
        // min_height and max_height so egui never auto-sizes the panel.  A
        // custom drag strip at the top of the panel content acts as the resize
        // handle.  This sidesteps egui's internal TopBottomPanel resize state
        // (stored in data_temp) which was being reset on every central-panel
        // content change, causing the console to snap back to 200 px.
        let screen_h = ctx
            .input(|i| i.viewport().inner_rect)
            .map_or(600.0, |r| r.height());
        let clamped_h = self.console_panel_height.clamp(120.0, screen_h * 0.75);
        self.console_panel_height = clamped_h;

        egui::TopBottomPanel::bottom("console_panel")
            .min_height(clamped_h)
            .max_height(clamped_h)
            .show(ctx, |ui| {
                // ── Drag strip ───────────────────────────────────────────────
                let strip_rect = egui::Rect::from_min_size(
                    ui.cursor().min,
                    egui::vec2(ui.available_width(), 5.0),
                );
                let drag = ui.allocate_rect(strip_rect, egui::Sense::drag());
                if drag.hovered() || drag.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeRow);
                }
                if drag.dragged() {
                    self.console_panel_height = (self.console_panel_height - drag.drag_delta().y)
                        .clamp(120.0, screen_h * 0.75);
                    ctx.request_repaint();
                }
                // Draw a faint line so the drag zone is discoverable
                let mid_y = strip_rect.center().y;
                ui.painter().hline(
                    strip_rect.x_range(),
                    mid_y,
                    egui::Stroke::new(1.0, egui::Color32::from_gray(80)),
                );

                self.draw_console_panel(ui, ctx);
            });

        // ── Right panel: model browser ────────────────────────────────────────
        // Width is pinned via min==max; the left-edge drag strip resizes it.
        let panel_w = self.models_panel_width.clamp(260.0, screen_h * 1.5);
        self.models_panel_width = panel_w;

        egui::SidePanel::right("models_panel")
            .min_width(panel_w)
            .max_width(panel_w)
            .show(ctx, |ui| {
                // ── Left-edge drag handle ─────────────────────────────────
                // Use `interact` (not `allocate_rect`) so the cursor is not
                // advanced and the scroll area still gets all available space.
                let panel_rect = ui.min_rect();
                let handle_rect =
                    egui::Rect::from_min_size(panel_rect.min, egui::vec2(6.0, panel_rect.height()));
                let drag = ui.interact(handle_rect, ui.id().with("resize"), egui::Sense::drag());
                if drag.hovered() || drag.dragged() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeColumn);
                }
                if drag.dragged() {
                    self.models_panel_width = (self.models_panel_width - drag.drag_delta().x)
                        .clamp(260.0, screen_h * 1.5);
                    ctx.request_repaint();
                }

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add_space(4.0);
                        self.draw_models_panel(ui, ctx);
                        ui.add_space(8.0);
                    });
            });

        // ── Central panel ────────────────────────────────────────────────────
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    self.draw_update_banner(ui, ctx);
                    self.draw_ollama_error_banner(ui);
                    self.draw_repair_banner(ui, ctx);
                    self.draw_proxy_controls(ui, ctx);
                    ui.add_space(8.0);
                    self.draw_mcp_section(ui);
                    ui.add_space(8.0);
                    ui.allocate_space(ui.available_size());
                });
        });

        // ── Settings window (floating, non-modal) ────────────────────────────
        if self.show_settings {
            self.draw_settings_window(ctx);
        }

        // Process deferred actions (require &mut self, outside draw closures)
        let pending_add = self.state.lock().unwrap().pending_add.take();
        if let Some((model_name, tag)) = pending_add {
            self.do_add_model(ctx.clone(), model_name, tag);
        }

        let pending_unload = self.state.lock().unwrap().pending_unload.take();
        if let Some(ollama_model) = pending_unload {
            self.do_unload(ctx.clone(), ollama_model);
        }

        let pending_switch = self.state.lock().unwrap().pending_switch.take();
        if let Some((name, old_model, new_model)) = pending_switch {
            self.do_switch_size(ctx.clone(), name, old_model, new_model);
        }

        let pending_remove = self.state.lock().unwrap().pending_remove.take();
        if let Some(name) = pending_remove {
            self.do_remove_model(name);
        }

        let pending_remove_mcp = self.state.lock().unwrap().pending_remove_mcp.take();
        if let Some(name) = pending_remove_mcp {
            self.do_remove_mcp_server(name);
        }

        let pending_split = self.state.lock().unwrap().pending_split_download.take();
        if let Some(req) = pending_split {
            self.do_start_split_download(ctx.clone(), req);
        }

        // Promote any new CPU-warning request into the modal field
        let pending_cpu_warning = self.state.lock().unwrap().pending_cpu_warning.take();
        if let Some(data) = pending_cpu_warning {
            self.cpu_warning_modal = Some(data);
        }

        // Show the CPU-only warning modal if active
        if let Some((model_name, tag)) = self.cpu_warning_modal.clone() {
            let mut confirmed = false;
            let mut dismissed = false;
            egui::Window::new("⚠  Model too large for GPU")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_min_width(360.0);
                    let display = if model_name.starts_with("hf.co/") {
                        ollama::hf_short_name(model_name.trim_start_matches("hf.co/"))
                    } else {
                        model_name.clone()
                    };
                    ui.label(RichText::new(format!(
                        "{}:{} requires more VRAM than your GPU has.",
                        display, tag
                    )));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "If downloaded, it will run on CPU only, which will be significantly \
                             slower than GPU inference.",
                        )
                        .weak(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Add anyway (CPU only)").clicked() {
                            confirmed = true;
                        }
                        if ui.button("Cancel").clicked() {
                            dismissed = true;
                        }
                    });
                });
            if confirmed {
                self.cpu_warning_modal = None;
                self.do_add_model(ctx.clone(), model_name, tag);
            } else if dismissed {
                self.cpu_warning_modal = None;
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Custom painter helpers (private — accessible to all child modules)
// ---------------------------------------------------------------------------

fn led(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        let r = 4.5_f32;
        ui.painter()
            .circle_filled(c, r + 2.5, color.linear_multiply(0.18));
        ui.painter().circle_filled(c, r, color);
        ui.painter().circle_filled(
            c + egui::vec2(-1.3, -1.3),
            r * 0.32,
            Color32::from_white_alpha(150),
        );
    }
}

fn led_off(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        let r = 4.5_f32;
        ui.painter()
            .circle_filled(c, r, Color32::from_rgb(45, 45, 45));
        ui.painter()
            .circle_stroke(c, r, egui::Stroke::new(1.0, color.linear_multiply(0.45)));
    }
}

/// Segmented VRAM bar: green = Ollama, amber = other GPU usage, dark = free.
fn draw_vram_bar(ui: &mut egui::Ui, gpu: &gpu::GpuInfo, loaded: &[ollama::LoadedModel]) {
    let total = gpu.total_mb as f32;
    let free = gpu.free_mb as f32;
    let used = (total - free).max(0.0);
    let ollama: f32 = loaded
        .iter()
        .map(|m| m.size_vram_mb as f32)
        .sum::<f32>()
        .min(used);
    let other = (used - ollama).max(0.0);

    let (rect, _) = ui.allocate_exact_size(egui::vec2(220.0, 14.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let w = rect.width();
    let h = rect.height();
    let cr = egui::CornerRadius::same(4);

    p.rect_filled(rect, cr, Color32::from_rgb(35, 35, 40));

    if ollama > 0.0 {
        let frac = (ollama / total).min(1.0);
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(w * frac, h)),
            cr,
            Color32::from_rgb(50, 165, 80),
        );
    }
    if other > 0.0 {
        let of = (ollama / total).min(1.0);
        let xf = (other / total).min(1.0 - of);
        p.rect_filled(
            egui::Rect::from_min_size(rect.min + egui::vec2(w * of, 0.0), egui::vec2(w * xf, h)),
            egui::CornerRadius::ZERO,
            Color32::from_rgb(200, 140, 40),
        );
    }

    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!(
            "{:.1} / {:.1} GB  ({}%)",
            used / 1024.0,
            total / 1024.0,
            (used / total * 100.0) as u32
        ),
        egui::FontId::proportional(10.0),
        Color32::WHITE,
    );
}

/// Horizontal CPU usage bar (blue → yellow → red).
fn draw_cpu_bar(ui: &mut egui::Ui, usage: f32) {
    let frac = usage.clamp(0.0, 1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(160.0, 14.0), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let cr = egui::CornerRadius::same(4);
    p.rect_filled(rect, cr, Color32::from_rgb(35, 35, 40));

    let bar_color = if frac < 0.5 {
        Color32::from_rgb(60, 130, 200)
    } else if frac < 0.8 {
        Color32::from_rgb(200, 160, 40)
    } else {
        Color32::from_rgb(200, 60, 60)
    };
    if frac > 0.0 {
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac, rect.height())),
            cr,
            bar_color,
        );
    }
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("CPU {:.0}%", frac * 100.0),
        egui::FontId::proportional(10.0),
        Color32::WHITE,
    );
}

fn draw_sparkline(ui: &mut egui::Ui, latencies: &[f64], width: f32, height: f32) {
    if latencies.len() < 2 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let max_val = latencies.iter().cloned().fold(f64::NAN, f64::max).max(1.0);
    let n = latencies.len();
    let points: Vec<egui::Pos2> = latencies
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + (i as f32 / (n - 1) as f32) * rect.width();
            let y = rect.bottom() - (v / max_val) as f32 * rect.height();
            egui::pos2(x, y)
        })
        .collect();
    let stroke = egui::Stroke::new(1.5, Color32::from_rgb(80, 160, 240));
    for w in points.windows(2) {
        ui.painter().line_segment([w[0], w[1]], stroke);
    }
}

fn pill_color(too_large: bool) -> Color32 {
    if too_large {
        Color32::from_rgb(160, 80, 30)
    } else {
        Color32::from_rgb(50, 90, 140)
    }
}

fn pill(ui: &mut egui::Ui, label: &str, too_large: bool) -> egui::Response {
    let color = pill_color(too_large);
    let text = RichText::new(label).small().color(Color32::WHITE);
    // sense::hover() only — not clickable, no selection change on mouse-over
    ui.add(
        egui::Button::new(text)
            .fill(color)
            .corner_radius(egui::CornerRadius::same(10))
            .sense(egui::Sense::hover()),
    )
}

fn pill_selected(ui: &mut egui::Ui, label: &str, too_large: bool) -> egui::Response {
    let base = pill_color(too_large);
    let color = Color32::from_rgb(
        (base.r() as u16 + 50).min(255) as u8,
        (base.g() as u16 + 50).min(255) as u8,
        (base.b() as u16 + 50).min(255) as u8,
    );
    let text = RichText::new(label).small().color(Color32::WHITE).strong();
    // White border indicates this size is currently selected
    ui.add(
        egui::Button::new(text)
            .fill(color)
            .stroke(egui::Stroke::new(1.5, Color32::WHITE))
            .corner_radius(egui::CornerRadius::same(10))
            .sense(egui::Sense::hover()),
    )
}

fn pill_button(ui: &mut egui::Ui, label: &str, too_large: bool) -> (egui::Response, bool) {
    let color = pill_color(too_large);
    let text = RichText::new(label).small().color(Color32::WHITE);
    let resp = ui.add(
        egui::Button::new(text)
            .fill(color)
            .corner_radius(egui::CornerRadius::same(10)),
    );
    // clicked(), not hovered() — hover must never change selection
    let clicked = resp.clicked();
    (resp, clicked)
}

fn parse_size_hint_gb(hint: &str) -> Option<f32> {
    hint.trim_end_matches("GB").trim().parse::<f32>().ok()
}

fn already_configured(config: &AppConfig, ollama_tag: &str) -> bool {
    config.models.iter().any(|m| m.ollama_model == ollama_tag)
}
