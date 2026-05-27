use crate::config::{config_path, data_dir, AppConfig, McpServerConfig, ModelConfig};
use crate::console::ConsolePane;
use crate::{gpu, health, ollama, process, setup, stats};
use crate::process::process_alive;
use egui::{Align, Color32, Layout, RichText};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const OLLAMA_DEFAULT_BASE: &str = "http://localhost:11434";

#[derive(Debug, Clone, PartialEq)]
enum LogLevel {
    All,
    Info,
    Warning,
    Error,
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

#[derive(Debug, Clone)]
pub struct ModelUiState {
    pub name: String,
    pub ollama_model: String,
    pub description: String,
    pub ollama_base: String,
    pub size_hint: String,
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
    pub pending_add: Option<(String, String)>,       // (model_name, tag)
    pub pending_unload: Option<String>,              // ollama_model string
    pub pending_switch: Option<(String, String, String)>, // (display_name, old_model, new_model)
    pub pending_cpu_warning: Option<(String, String)>,    // (model_name, tag) → opens modal
    pub pending_remove: Option<String>,              // display_name → remove from config
    pub pending_remove_mcp: Option<String>,          // mcp server name → remove from config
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
}

impl GuiState {
    fn from_config(cfg: &AppConfig) -> Self {
        let models = cfg
            .models
            .iter()
            .map(|m| ModelUiState {
                name: m.name.clone(),
                ollama_model: m.ollama_model.clone(),
                description: m.description.clone(),
                ollama_base: m.ollama_base.clone(),
                size_hint: m.size_hint.clone(),
                status: ModelStatus::Unknown,
                size_bytes: 0,
                digest: String::new(),
                update_available: None,
                update_check_started: false,
                available_tags: None,
                tags_loading: true,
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
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum McpTransport {
    Http,
    Stdio,
}

// ---------------------------------------------------------------------------
// App struct
// ---------------------------------------------------------------------------

/// Which tab is active in the Settings window.
#[derive(Debug, Clone, PartialEq)]
enum SettingsTab {
    Components,
    Server,
    Advanced,
}

pub struct LLMManagerApp {
    state: Arc<Mutex<GuiState>>,
    config: AppConfig,
    polling_started: bool,
    popular_fetch_started: bool,
    model_tags_fetch_started: bool,
    hf_popular_fetch_started: bool,
    component_check_started: bool,
    db_url: String,
    /// Model pending CPU-only confirmation: (model_name, tag)
    cpu_warning_modal: Option<(String, String)>,
    // MCP server add-form state
    mcp_new_name: String,
    mcp_new_transport: McpTransport,
    mcp_new_url: String,
    mcp_new_command: String,
    mcp_new_args: String,
    mcp_add_error: Option<String>,
    // Settings window
    show_settings: bool,
    settings_tab: SettingsTab,
    // API key display (shared between proxy controls and Settings window)
    key_revealed: bool,
    // Console panel UI state
    log_level_filter: LogLevel,
    log_model_filter: String,
    console_input: String,
    log_tail_started: bool,
}

impl LLMManagerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: AppConfig) -> Self {
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        cc.egui_ctx.set_style(style);

        let state = Arc::new(Mutex::new(GuiState::from_config(&config)));
        state.lock().unwrap().gpu_info = gpu::detect();

        let db_url = config.server.database_url.clone().unwrap_or_default();

        Self {
            state,
            config,
            polling_started: false,
            popular_fetch_started: false,
            model_tags_fetch_started: false,
            hf_popular_fetch_started: false,
            component_check_started: false,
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
            log_tail_started: false,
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
        if !self.component_check_started {
            self.component_check_started = true;
            start_component_check(Arc::clone(&self.state), ctx.clone());
        }

        ctx.request_repaint_after(Duration::from_secs(3));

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
                    ui.label(format!("LiteLLM — {label}"));
                    led(ui, color);
                });
            });

            // System resource bars
            {
                let s = self.state.lock().unwrap();
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if let Some(gpu) = &s.gpu_info {
                        ui.label(
                            RichText::new(&gpu.name)
                                .small()
                                .color(Color32::from_rgb(155, 155, 155)),
                        );
                        draw_vram_bar(ui, gpu, &s.ollama_loaded);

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

                    // CPU bar pinned to the far right
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        draw_cpu_bar(ui, s.cpu_usage);
                    });
                });
            }
            ui.add_space(4.0);
        });

        // ── Console bottom panel (always-visible, user-resizable) ────────────
        egui::TopBottomPanel::bottom("console_panel")
            .resizable(true)
            .min_height(120.0)
            .max_height(500.0)
            .show(ctx, |ui| {
                self.draw_console_panel(ui, ctx);
            });

        // ── Central panel ────────────────────────────────────────────────────
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(4.0);
                    self.draw_ollama_error_banner(ui);
                    self.draw_repair_banner(ui, ctx);
                    self.draw_proxy_controls(ui, ctx);
                    ui.add_space(8.0);
                    self.draw_setup_section(ui, ctx);
                    ui.add_space(8.0);
                    self.draw_models_section(ui, ctx);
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
                            "It will run on CPU only, which will be significantly slower \
                             than GPU inference.",
                        )
                        .weak(),
                    );
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Download anyway (CPU only)").clicked() {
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
// Custom painter helpers
// ---------------------------------------------------------------------------

fn led(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        let r = 4.5_f32;
        ui.painter().circle_filled(c, r + 2.5, color.linear_multiply(0.18));
        ui.painter().circle_filled(c, r, color);
        ui.painter()
            .circle_filled(c + egui::vec2(-1.3, -1.3), r * 0.32, Color32::from_white_alpha(150));
    }
}

fn led_off(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let c = rect.center();
        let r = 4.5_f32;
        ui.painter().circle_filled(c, r, Color32::from_rgb(45, 45, 45));
        ui.painter()
            .circle_stroke(c, r, egui::Stroke::new(1.0, color.linear_multiply(0.45)));
    }
}

/// Segmented VRAM bar: green = Ollama, amber = other GPU usage, dark = free.
fn draw_vram_bar(ui: &mut egui::Ui, gpu: &gpu::GpuInfo, loaded: &[ollama::LoadedModel]) {
    let total = gpu.total_mb as f32;
    let free = gpu.free_mb as f32;
    let used = (total - free).max(0.0);
    let ollama: f32 = loaded.iter().map(|m| m.size_vram_mb as f32).sum::<f32>().min(used);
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
            egui::Rect::from_min_size(
                rect.min + egui::vec2(w * of, 0.0),
                egui::vec2(w * xf, h),
            ),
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

    if frac > 0.0 {
        let bar_color = if frac < 0.6 {
            Color32::from_rgb(50, 130, 210)
        } else if frac < 0.85 {
            Color32::from_rgb(220, 170, 40)
        } else {
            Color32::from_rgb(210, 60, 60)
        };
        p.rect_filled(
            egui::Rect::from_min_size(rect.min, egui::vec2(rect.width() * frac, rect.height())),
            cr,
            bar_color,
        );
    }

    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        format!("CPU  {:.0}%", frac * 100.0),
        egui::FontId::proportional(10.0),
        Color32::WHITE,
    );
}

/// Draw a small latency sparkline using `egui::Painter`.
fn draw_sparkline(ui: &mut egui::Ui, latencies: &[f64], width: f32, height: f32) {
    if latencies.len() < 2 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let max_ms = latencies.iter().cloned().fold(f64::NEG_INFINITY, f64::max).max(1.0);
    let p = ui.painter();
    p.rect_filled(rect, egui::CornerRadius::same(2), Color32::from_rgb(25, 25, 30));
    let n = latencies.len();
    let dx = width / (n - 1) as f32;
    let points: Vec<egui::Pos2> = latencies
        .iter()
        .enumerate()
        .map(|(i, &ms)| {
            let x = rect.min.x + i as f32 * dx;
            let y = rect.max.y - (ms / max_ms) as f32 * height * 0.9;
            egui::pos2(x, y)
        })
        .collect();
    for w in points.windows(2) {
        p.line_segment(
            [w[0], w[1]],
            egui::Stroke::new(1.2, Color32::from_rgb(70, 170, 110)),
        );
    }
}

/// Format a token count compactly: 1_234_567 → "1.2M", 45_678 → "45.7K", 999 → "999".
fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

// ---------------------------------------------------------------------------
// Pill helpers
// ---------------------------------------------------------------------------

fn pill_color(too_large: bool) -> Color32 {
    if too_large {
        Color32::from_rgb(200, 95, 20)
    } else {
        Color32::from_rgb(40, 120, 70)
    }
}

/// Non-clickable informational pill.
fn pill(ui: &mut egui::Ui, label: &str, too_large: bool) -> egui::Response {
    egui::Frame::new()
        .fill(pill_color(too_large))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().color(Color32::WHITE));
        })
        .response
}

/// Non-clickable pill with white outline — marks the currently configured size.
fn pill_selected(ui: &mut egui::Ui, label: &str, too_large: bool) -> egui::Response {
    egui::Frame::new()
        .fill(pill_color(too_large))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(6, 2))
        .stroke(egui::Stroke::new(1.5, Color32::WHITE))
        .show(ui, |ui| {
            ui.label(RichText::new(label).small().color(Color32::WHITE).strong());
        })
        .response
}

/// Clickable pill — fully custom-painted to own its interaction zone directly.
///
/// `egui::Button` uses auto-increment IDs that drift when conditional widgets
/// appear before this pill, making click detection unreliable.  By calling
/// `allocate_exact_size(Sense::click())` ourselves and painting manually we
/// get a `Response` whose click/hover state is tied only to this rect — no ID
/// collision, no z-order fighting with a second `interact` call.
fn pill_button(ui: &mut egui::Ui, label: &str, too_large: bool) -> (egui::Response, bool) {
    let font_id = egui::FontId::proportional(11.0);
    let galley = ui.painter().layout_no_wrap(label.to_string(), font_id, Color32::WHITE);
    let h_pad = 8.0_f32;
    let v_pad = 3.0_f32;
    let desired = egui::vec2(
        galley.rect.width() + h_pad * 2.0,
        (galley.rect.height() + v_pad * 2.0).max(18.0),
    );
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if resp.hovered() {
            pill_color(too_large).linear_multiply(1.25)
        } else {
            pill_color(too_large)
        };
        ui.painter().rect_filled(rect, egui::CornerRadius::same(8), fill);
        ui.painter().galley(
            egui::pos2(
                rect.min.x + h_pad,
                rect.center().y - galley.rect.height() * 0.5,
            ),
            galley,
            Color32::WHITE,
        );
    }
    let clicked = resp.clicked();
    (resp, clicked)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn parse_size_hint_gb(hint: &str) -> Option<f32> {
    hint.split_whitespace().next()?.parse::<f32>().ok()
}

fn already_configured(config: &AppConfig, ollama_tag: &str) -> bool {
    config.models.iter().any(|m| m.ollama_model == ollama_tag)
}

// ---------------------------------------------------------------------------
// Section drawing
// ---------------------------------------------------------------------------

impl LLMManagerApp {
    fn draw_proxy_controls(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (running, starting, stopping, proxy_url, admin_ui_healthy) = {
            let s = self.state.lock().unwrap();
            let url = format!("http://{}:{}", s.proxy_host, s.proxy_port);
            (s.litellm_pid_alive, s.litellm_starting, s.litellm_stopping, url, s.admin_ui_healthy)
        };

        let ui_url = format!("{proxy_url}/ui");
        let docs_url = format!("{proxy_url}/docs");
        let has_db = !self.db_url.is_empty();

        ui.group(|ui| {
            ui.set_width(ui.available_width());

            ui.horizontal(|ui| {
                ui.label(RichText::new("LiteLLM Proxy").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(&proxy_url).monospace().weak());
                });
            });
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                let start_ok = !running && !starting && !stopping;
                let stop_ok = running && !stopping && !starting;
                if ui.add_enabled(start_ok, egui::Button::new("Start")).clicked() {
                    self.do_start(ctx.clone());
                }
                if ui.add_enabled(stop_ok, egui::Button::new("Stop")).clicked() {
                    self.do_stop(ctx.clone());
                }
                if ui.add_enabled(running, egui::Button::new("Restart")).clicked() {
                    self.do_restart(ctx.clone());
                }
                ui.separator();
                let open_ui_btn = ui.add_enabled(running, egui::Button::new("Open UI"))
                    .on_disabled_hover_text("Start the proxy to open the admin UI");
                if open_ui_btn.clicked() {
                    let _ = open::that(&ui_url);
                }
                if admin_ui_healthy {
                    led(ui, Color32::GREEN);
                } else if has_db {
                    led_off(ui, Color32::YELLOW);
                } else {
                    led_off(ui, Color32::GRAY);
                }
                if ui.button("API Docs").clicked() {
                    let _ = open::that(&docs_url);
                }
            });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.label(RichText::new("API key:").weak().small());
                let key = &self.config.server.api_key;
                let display = if self.key_revealed {
                    key.clone()
                } else {
                    format!("{}…", &key[..8.min(key.len())])
                };
                ui.label(RichText::new(&display).monospace().small());
                if ui.small_button(if self.key_revealed { "Hide" } else { "Reveal" }).clicked() {
                    self.key_revealed = !self.key_revealed;
                }
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(key.clone());
                }
                ui.label(RichText::new("(Bearer token + /ui password)").weak().small());
            });

            ui.add_space(2.0);
            ui.horizontal(|ui| {
                if admin_ui_healthy {
                    led(ui, Color32::GREEN);
                    ui.label(RichText::new("Admin UI live — open it with the button above").small());
                } else if has_db {
                    led_off(ui, Color32::YELLOW);
                    let kind = if self.db_url.starts_with("sqlite") { "SQLite" } else { "PostgreSQL" };
                    ui.label(RichText::new(format!("{kind} configured — start proxy to activate admin UI")).small().weak());
                } else {
                    led_off(ui, Color32::GRAY);
                    ui.label(RichText::new("Admin UI disabled — configure a database URL below").small().weak());
                }
            });
            {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("DATABASE_URL:").small());
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.db_url)
                            .hint_text("postgresql://user:pass@localhost/litellm  or  sqlite:///path/litellm.db")
                            .desired_width(340.0)
                            .font(egui::TextStyle::Monospace),
                    );
                    if resp.lost_focus() && !self.db_url.is_empty() {
                        self.save_db_url();
                    }
                    if ui.add_enabled(!self.db_url.is_empty(), egui::Button::new("Save")).clicked() {
                        self.save_db_url();
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Quick:").small().weak());
                    let sqlite_path = data_dir().join("litellm.db");
                    let sqlite_url = format!("sqlite:///{}", sqlite_path.display());
                    if ui.small_button("Use local SQLite")
                        .on_hover_text(format!("Fills in {sqlite_url}\nEnables usage stats; virtual keys require PostgreSQL"))
                        .clicked()
                    {
                        self.db_url = sqlite_url;
                        self.save_db_url();
                    }
                    ui.label(RichText::new("·").small().weak());
                    ui.label(
                        RichText::new(
                            "PostgreSQL: docker run -d --name litellm-db \
                             -e POSTGRES_PASSWORD=litellm -e POSTGRES_DB=litellm \
                             -p 5432:5432 postgres:16",
                        )
                        .small()
                        .weak()
                        .monospace(),
                    );
                });
            }
        });
    }

    fn save_db_url(&mut self) {
        let url = self.db_url.trim().to_string();
        if url.is_empty() {
            return;
        }
        self.config.server.database_url = Some(url.clone());
        if let Err(e) = self.config.save(&config_path()) {
            eprintln!("Failed to save config: {e}");
        } else if let Ok(fresh) = AppConfig::load(&config_path()) {
            self.config = fresh;
        }
    }

    fn draw_setup_section(&self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (ready, in_progress) = {
            let s = self.state.lock().unwrap();
            (s.setup_ready, s.setup_in_progress)
        };

        // Hide this section once setup is complete and no run is in progress.
        if ready && !in_progress {
            return;
        }

        ui.group(|ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Environment Setup").strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new("Output is shown in the console below")
                            .weak()
                            .small(),
                    );
                });
            });
            ui.add_space(4.0);

            if in_progress {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label("Setup in progress — see the console for details…");
                });
            } else {
                // Not ready, not in progress
                ui.horizontal(|ui| {
                    ui.colored_label(Color32::YELLOW, "⚠  Python environment not set up.");
                    if ui.button("Run Setup").clicked() {
                        self.do_setup(ctx.clone());
                    }
                });
            }
        });
    }

    fn draw_models_section(&self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (ollama_online, models, ollama_loaded, gpu_info) = {
            let s = self.state.lock().unwrap();
            (
                s.ollama_online,
                s.models.clone(),
                s.ollama_loaded.clone(),
                s.gpu_info.clone(),
            )
        };

        ui.horizontal(|ui| {
            ui.label(RichText::new("Ollama Models").size(16.0).strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ollama_online {
                    ui.label(RichText::new("Ollama Online").small());
                    led(ui, Color32::GREEN);
                } else {
                    ui.label(RichText::new("Ollama Offline").small());
                    led_off(ui, Color32::LIGHT_RED);
                }
            });
        });

        let models_dir = ollama::models_dir();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Stored in:").weak().small());
            ui.label(
                RichText::new(models_dir.display().to_string())
                    .monospace()
                    .small()
                    .weak(),
            );
            if ui.small_button("Open folder").clicked() {
                let _ = open::that(&models_dir);
            }
        });
        ui.add_space(6.0);

        // ── Configured models ─────────────────────────────────────────────
        if models.is_empty() {
            ui.colored_label(
                Color32::GRAY,
                "No models configured — run `llm-manager config init` to populate defaults.",
            );
        } else {
            for model in &models {
                let loaded_vram_mb = if matches!(model.status, ModelStatus::Deleting) {
                    // Deleting — suppress the "In VRAM" badge so it doesn't flash during eviction
                    None
                } else {
                    ollama_loaded
                        .iter()
                        .find(|l| ollama::tag_matches(&l.name, &model.ollama_model))
                        .map(|l| l.size_vram_mb)
                };
                self.draw_model_card(ui, ctx, model, ollama_online, &gpu_info, loaded_vram_mb);
                ui.add_space(6.0);
            }
        }

        ui.add_space(4.0);
        ui.separator();
        ui.add_space(4.0);

        self.draw_search_section(ui, ctx, &gpu_info);
        ui.add_space(8.0);

        self.draw_popular_section(ui, &gpu_info);
        ui.add_space(8.0);

        self.draw_hf_section(ui, ctx, &gpu_info);
    }

    fn draw_search_section(
        &self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        gpu_info: &Option<gpu::GpuInfo>,
    ) {
        let (busy, error, results) = {
            let s = self.state.lock().unwrap();
            (s.search_busy, s.search_error.clone(), s.search_results.clone())
        };

        egui::CollapsingHeader::new(RichText::new("Search Ollama Registry").strong().small())
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);
                {
                    let mut s = self.state.lock().unwrap();
                    ui.horizontal(|ui| {
                        let te = ui.add(
                            egui::TextEdit::singleline(&mut s.search_query_buf)
                                .hint_text("e.g. llama3, qwen, mistral…")
                                .desired_width(240.0),
                        );
                        let enter = te.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let clicked = ui
                            .add_enabled(
                                !busy && !s.search_query_buf.is_empty(),
                                egui::Button::new("Search"),
                            )
                            .clicked();
                        if (enter || clicked) && !s.search_query_buf.is_empty() {
                            s.search_trigger = true;
                        }
                        if busy {
                            ui.add(egui::Spinner::new());
                        }
                    });
                }

                let trigger = {
                    let mut s = self.state.lock().unwrap();
                    let t = s.search_trigger;
                    s.search_trigger = false;
                    t
                };
                if trigger {
                    let q = self.state.lock().unwrap().search_query_buf.clone();
                    self.do_search_bg(ctx.clone(), q);
                }

                if let Some(err) = &error {
                    ui.colored_label(Color32::LIGHT_RED, format!("Search failed: {err}"));
                }

                ui.add_space(4.0);
                for entry in &results {
                    self.draw_registry_card(ui, entry, gpu_info, false);
                    ui.add_space(4.0);
                }
            });
    }

    fn draw_popular_section(&self, ui: &mut egui::Ui, gpu_info: &Option<gpu::GpuInfo>) {
        let (popular, popular_loaded) = {
            let s = self.state.lock().unwrap();
            (s.popular_results.clone(), s.popular_loaded)
        };

        let gpu_total_mb = gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(u64::MAX);

        let fitting: Vec<&SearchResultEntry> = popular
            .iter()
            .filter(|e| {
                // Hide models confirmed not in the registry (manifest 404).
                if e.registry_available == Some(false) {
                    return false;
                }
                // Hide models whose family is already in the configuration.
                if self.config.models.iter().any(|m| {
                    m.ollama_model.split(':').next() == Some(e.model.name.as_str())
                }) {
                    return false;
                }
                match &e.tags {
                    Some(tags) if !tags.is_empty() => {
                        // Sizes known: only show if at least one fits the GPU.
                        tags.iter().any(|t| {
                            ollama::estimate_vram_gb(t)
                                .is_some_and(|v| (v * 1024.0) as u64 <= gpu_total_mb)
                        })
                    }
                    Some(_) => {
                        // Tags fetched but empty — JS-rendered page, size unknown.
                        // We can't confirm it fits the GPU, so hide it.
                        false
                    }
                    None => true, // Still loading — show with spinner until we know.
                }
            })
            .take(10)
            .collect();

        ui.label(
            RichText::new(if gpu_info.is_some() {
                "Popular models that fit your GPU"
            } else {
                "Popular models"
            })
            .strong()
            .small(),
        );
        ui.add_space(4.0);

        if fitting.is_empty() && !popular_loaded {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(RichText::new("Loading popular models…").small().weak());
            });
            return;
        }

        for entry in fitting {
            self.draw_registry_card(ui, entry, gpu_info, true);
            ui.add_space(4.0);
        }
    }

    fn draw_registry_card(
        &self,
        ui: &mut egui::Ui,
        entry: &SearchResultEntry,
        gpu_info: &Option<gpu::GpuInfo>,
        gpu_only_tags: bool,
    ) {
        let gpu_total_mb = gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(u64::MAX);

        // Compute the auto-download target (largest GPU-fitting; fallback: smallest)
        let auto_target: Option<(String, bool)> = entry.tags.as_ref().and_then(|tags| {
            // Largest tag whose VRAM estimate fits
            let best_gpu = tags.iter()
                .filter_map(|t| ollama::estimate_vram_gb(t).map(|v| (t, v)))
                .filter(|(_, v)| (v * 1024.0) as u64 <= gpu_total_mb)
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(t, _)| (t.clone(), false));

            best_gpu.or_else(|| {
                // All too large — pick smallest by estimate, else first tag
                tags.iter()
                    .min_by_key(|t| {
                        (ollama::estimate_vram_gb(t).unwrap_or(f32::MAX) * 1000.0) as u64
                    })
                    .map(|t| (t.clone(), true)) // true = CPU-only warning
            })
        });

        ui.push_id(&entry.model.name, |ui| { ui.group(|ui| {
            ui.set_width(ui.available_width());

            // ── Row 1: name  |  [right] size estimate + Download button ───
            ui.horizontal(|ui| {
                ui.label(RichText::new(&entry.model.name).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match &auto_target {
                        Some((tag, is_cpu_only)) => {
                            let full_tag = format!("{}:{}", entry.model.name, tag);
                            let already_added = already_configured(&self.config, &full_tag);
                            let btn_label = if already_added {
                                "✓ Added"
                            } else if *is_cpu_only {
                                "Download (CPU)"
                            } else {
                                "Download"
                            };
                            if ui.add_enabled(!already_added, egui::Button::new(btn_label)).clicked() {
                                if *is_cpu_only {
                                    self.state.lock().unwrap().pending_cpu_warning =
                                        Some((entry.model.name.clone(), tag.clone()));
                                } else {
                                    self.state.lock().unwrap().pending_add =
                                        Some((entry.model.name.clone(), tag.clone()));
                                }
                            }
                            if let Some(gb) = ollama::estimate_vram_gb(tag) {
                                ui.label(
                                    RichText::new(format!("~{gb:.0} GB"))
                                        .color(Color32::from_rgb(160, 160, 170)),
                                );
                            }
                        }
                        None => {
                            if entry.tags_loading {
                                ui.add(egui::Spinner::new().size(14.0));
                            } else {
                                if ui.button("Download").clicked() {
                                    self.state.lock().unwrap().pending_add =
                                        Some((entry.model.name.clone(), "latest".to_string()));
                                }
                            }
                        }
                    }
                });
            });

            // ── Row 2: description (left 60%, readable) ────────────────────
            if !entry.model.description.is_empty() {
                ui.add_space(2.0);
                let half_w = (ui.available_width() * 0.6).max(220.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(half_w, f32::INFINITY),
                    egui::Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&entry.model.description)
                                    .size(12.0)
                                    .color(Color32::from_rgb(195, 195, 205)),
                            )
                            .wrap(),
                        );
                    },
                );
            }

            // ── Row 3: individual size pills (own row, no layout conflicts) ─
            {
                let show_pills = match &entry.tags {
                    Some(tags) => !tags.is_empty(),
                    None => entry.tags_loading,
                };
                if show_pills {
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if let Some(tags) = &entry.tags {
                            for tag in tags.iter().take(10) {
                                let vram_gb = ollama::estimate_vram_gb(tag);
                                let too_large = gpu_info
                                    .as_ref()
                                    .is_some_and(|g| vram_gb.is_some_and(|v| g.too_large(v)));
                                if gpu_only_tags && too_large {
                                    continue;
                                }
                                let full_tag = format!("{}:{}", entry.model.name, tag);
                                let already_added = already_configured(&self.config, &full_tag);
                                if already_added {
                                    let resp = pill(ui, tag, false);
                                    resp.on_hover_text("Already in your configured models");
                                } else {
                                    let (resp, clicked) = pill_button(ui, tag, too_large);
                                    if too_large {
                                        resp.on_hover_text(
                                            "Too large for GPU — will run on CPU (very slow)",
                                        );
                                    } else if let Some(gb) = vram_gb {
                                        resp.on_hover_text(format!(
                                            "~{gb:.1} GB VRAM — click to add"
                                        ));
                                    }
                                    if clicked {
                                        if too_large {
                                            self.state.lock().unwrap().pending_cpu_warning =
                                                Some((entry.model.name.clone(), tag.clone()));
                                        } else {
                                            self.state.lock().unwrap().pending_add =
                                                Some((entry.model.name.clone(), tag.clone()));
                                        }
                                    }
                                }
                            }
                        } else if entry.tags_loading {
                            ui.add(egui::Spinner::new().size(12.0));
                        }
                    });
                }
            }
        }); }); // group + push_id
    }

    fn draw_model_card(
        &self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        model: &ModelUiState,
        ollama_online: bool,
        gpu_info: &Option<gpu::GpuInfo>,
        loaded_vram_mb: Option<u64>,
    ) {
        let family = model.ollama_model.split(':').next().unwrap_or(&model.name);
        let current_tag = model.ollama_model.split(':').nth(1).unwrap_or("latest");

        ui.push_id(&model.name, |ui| { ui.group(|ui| {
            ui.set_width(ui.available_width());

            // ── Row 1: name / tag  ·  [right] status + action buttons ─────
            ui.horizontal(|ui| {
                ui.label(RichText::new(&model.name).strong().size(14.0));
                ui.label(
                    RichText::new(format!("({})", model.ollama_model))
                        .small()
                        .weak(),
                );

                if let Some(mb) = loaded_vram_mb {
                    let (badge, color) = if mb == 0 {
                        ("Loaded (CPU)".to_string(), Color32::from_rgb(200, 160, 60))
                    } else {
                        (
                            format!("in VRAM ({:.1} GB)", mb as f32 / 1024.0),
                            Color32::from_rgb(100, 200, 130),
                        )
                    };
                    ui.label(RichText::new(badge).small().color(color));
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match &model.status {
                        ModelStatus::Available => {
                            if ui.small_button("Re-download").clicked() {
                                self.do_pull(ctx.clone(), model);
                            }
                            if ui.small_button("Delete").clicked() {
                                self.do_delete(ctx.clone(), model);
                            }
                            if loaded_vram_mb.is_some()
                                && ui.small_button("Unload").clicked()
                            {
                                self.state.lock().unwrap().pending_unload =
                                    Some(model.ollama_model.clone());
                            }
                            if model.size_bytes > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "{:.1} GB",
                                        model.size_bytes as f64 / 1_073_741_824.0
                                    ))
                                    .small()
                                    .weak(),
                                );
                            }
                            // Update-available badge
                            if model.update_available == Some(true)
                                && ui.small_button("↑ Update").on_hover_text("A newer version is available in the registry").clicked() {
                                self.do_pull(ctx.clone(), model);
                            }
                            ui.label(RichText::new("Available").small().color(Color32::GREEN));
                            led(ui, Color32::GREEN);
                        }
                        ModelStatus::Deleting => {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.colored_label(Color32::YELLOW, "Deleting…");
                        }
                        ModelStatus::NotFound => {
                            if ollama_online {
                                let queued = {
                                    let s = self.state.lock().unwrap();
                                    s.pull_queue.iter().any(|r| r.model_name == model.name)
                                };
                                if queued {
                                    if ui.small_button("Dequeue").clicked() {
                                        let mut s = self.state.lock().unwrap();
                                        s.pull_queue.retain(|r| r.model_name != model.name);
                                    }
                                    ui.label(RichText::new("Queued").small().color(Color32::LIGHT_BLUE));
                                } else if ui.button("Download").clicked() {
                                    self.do_pull(ctx.clone(), model);
                                }
                                if !model.size_hint.is_empty() {
                                    ui.label(RichText::new(&model.size_hint).small().weak());
                                }
                            }
                            if ui.small_button("Remove").clicked() {
                                self.state.lock().unwrap().pending_remove =
                                    Some(model.name.clone());
                            }
                            ui.label(RichText::new("Not downloaded").small().weak());
                            led_off(ui, Color32::GRAY);
                        }
                        ModelStatus::Pulling { fraction, text } => {
                            let frac = *fraction;
                            let pct = if frac > 0.0 {
                                format!("{:.0}%", frac * 100.0)
                            } else {
                                text.clone()
                            };
                            // Cancel button for the active pull
                            let is_active = self.state.lock().unwrap()
                                .active_pull_name.as_deref() == Some(&model.name);
                            if is_active && ui.small_button("Cancel").clicked() {
                                if let Some(cancel) = self.state.lock().unwrap().active_cancel.clone() {
                                    cancel.store(true, Ordering::Relaxed);
                                }
                            }
                            ui.add(
                                egui::ProgressBar::new(frac)
                                    .desired_width(160.0)
                                    .text(pct),
                            );
                            ui.label(
                                RichText::new("Downloading").small().color(Color32::LIGHT_BLUE),
                            );
                        }
                        ModelStatus::PullError(e) => {
                            if ollama_online && ui.small_button("Retry").clicked() {
                                self.do_pull(ctx.clone(), model);
                            }
                            ui.colored_label(Color32::RED, "Error");
                            ui.label(RichText::new(e).small().color(Color32::RED));
                        }
                        ModelStatus::Unknown => {
                            ui.add(egui::Spinner::new().size(12.0));
                            ui.label(RichText::new("Checking…").small().weak());
                        }
                    }
                });
            });

            // ── Row 2: description ─────────────────────────────────────────
            if !model.description.is_empty() {
                ui.add_space(2.0);
                let half_w = (ui.available_width() * 0.6).max(220.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(half_w, f32::INFINITY),
                    egui::Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(&model.description)
                                    .size(12.0)
                                    .color(Color32::from_rgb(195, 195, 205)),
                            )
                            .wrap(),
                        );
                    },
                );
            }

            // ── Row 3: size pills (sorted smallest → largest) ─────────────
            {
                let has_current = !current_tag.is_empty() && current_tag != "latest";
                match &model.available_tags {
                    None => {
                        // Suppress tags-loading spinner while a pull is in progress —
                        // the progress bar already communicates status.
                        let is_pulling = matches!(model.status, ModelStatus::Pulling { .. });
                        if has_current || (model.tags_loading && !is_pulling) {
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                if has_current {
                                    let vram_gb = parse_size_hint_gb(&model.size_hint)
                                        .or_else(|| ollama::estimate_vram_gb(current_tag));
                                    let too_large = gpu_info.as_ref().is_some_and(|g| {
                                        vram_gb.is_some_and(|v| g.too_large(v))
                                    });
                                    let is_downloaded =
                                        matches!(model.status, ModelStatus::Available);
                                    let resp = if is_downloaded {
                                        pill_selected(ui, current_tag, too_large)
                                    } else {
                                        pill(ui, current_tag, too_large)
                                    };
                                    if too_large {
                                        resp.on_hover_text(
                                            "Too large for GPU — will run on CPU (very slow)",
                                        );
                                    } else if let Some(gb) = vram_gb {
                                        resp.on_hover_text(format!(
                                            "~{gb:.1} GB VRAM — current size"
                                        ));
                                    }
                                }
                                if model.tags_loading && !is_pulling {
                                    ui.add(egui::Spinner::new().size(10.0));
                                }
                            });
                        }
                    }
                    Some(tags) => {
                        // Tags loaded — iterate in sorted order; current tag shown as selected.
                        // When configured without an explicit tag (current_tag == "latest") and
                        // there is exactly one size available, treat that size as the current one
                        // because :latest is an alias for it.
                        let effective_current = if current_tag == "latest" {
                            let non_latest: Vec<&String> =
                                tags.iter().filter(|t| t.as_str() != "latest").collect();
                            if non_latest.len() == 1 {
                                non_latest[0].as_str()
                            } else {
                                current_tag
                            }
                        } else {
                            current_tag
                        };

                        let has_any = !tags.is_empty() || has_current;
                        if has_any {
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                let mut current_shown = false;
                                for tag in tags.iter().take(12) {
                                    if tag == "latest" {
                                        continue;
                                    }
                                    let vram_gb = ollama::estimate_vram_gb(tag);
                                    let too_large = gpu_info.as_ref().is_some_and(|g| {
                                        vram_gb.is_some_and(|v| g.too_large(v))
                                    });

                                    if tag == effective_current {
                                        current_shown = true;
                                        let is_downloaded =
                                            matches!(model.status, ModelStatus::Available);
                                        let resp = if is_downloaded {
                                            pill_selected(ui, tag, too_large)
                                        } else {
                                            pill(ui, tag, too_large)
                                        };
                                        if too_large {
                                            resp.on_hover_text(
                                                "Too large for GPU — will run on CPU (very slow)",
                                            );
                                        } else if let Some(gb) = vram_gb {
                                            resp.on_hover_text(format!(
                                                "~{gb:.1} GB VRAM — current size"
                                            ));
                                        }
                                    } else {
                                        let (resp, clicked) = pill_button(ui, tag, too_large);
                                        if too_large {
                                            resp.on_hover_text(format!(
                                                "~{:.1} GB — too large for GPU, will run on CPU. \
                                                 Click to switch.",
                                                vram_gb.unwrap_or(0.0)
                                            ));
                                        } else if let Some(gb) = vram_gb {
                                            resp.on_hover_text(format!(
                                                "~{gb:.1} GB VRAM — click to switch to this size"
                                            ));
                                        } else {
                                            resp.on_hover_text("Click to switch to this size");
                                        }
                                        if clicked {
                                            self.state.lock().unwrap().pending_switch = Some((
                                                model.name.clone(),
                                                model.ollama_model.clone(),
                                                format!("{}:{}", family, tag),
                                            ));
                                        }
                                    }
                                }
                                // If current_tag wasn't in the fetched list, append it
                                if !current_shown && has_current {
                                    let vram_gb = parse_size_hint_gb(&model.size_hint)
                                        .or_else(|| ollama::estimate_vram_gb(current_tag));
                                    let too_large = gpu_info.as_ref().is_some_and(|g| {
                                        vram_gb.is_some_and(|v| g.too_large(v))
                                    });
                                    let is_downloaded =
                                        matches!(model.status, ModelStatus::Available);
                                    let resp = if is_downloaded {
                                        pill_selected(ui, current_tag, too_large)
                                    } else {
                                        pill(ui, current_tag, too_large)
                                    };
                                    if too_large {
                                        resp.on_hover_text(
                                            "Too large for GPU — will run on CPU (very slow)",
                                        );
                                    } else if let Some(gb) = vram_gb {
                                        resp.on_hover_text(format!(
                                            "~{gb:.1} GB VRAM — current size"
                                        ));
                                    }
                                }
                            });
                        }
                    }
                }
            }

            // ── Row 4: download progress ───────────────────────────────────
            if let ModelStatus::Pulling { fraction, text } = &model.status {
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(*fraction)
                        .desired_width(ui.available_width())
                        .animate(true),
                );
                ui.label(RichText::new(text).small().weak());
            }

            // ── Row 5: per-model request stats + sparkline ─────────────────
            let stats_opt = {
                let s = self.state.lock().unwrap();
                s.model_stats.get(&model.name).cloned()
            };
            if let Some(ref st) = stats_opt {
                if st.requests > 0 {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} reqs · {}→{} tok · p50 {:.1}s · p95 {:.1}s",
                                st.requests,
                                format_tokens(st.tokens_in),
                                format_tokens(st.tokens_out),
                                st.latency_p50_ms / 1000.0,
                                st.latency_p95_ms / 1000.0,
                            ))
                            .small()
                            .weak(),
                        );
                        if !st.recent_latencies.is_empty() {
                            draw_sparkline(ui, &st.recent_latencies, 80.0, 16.0);
                        }
                    });
                }
            }
        }); }); // group + push_id
    }

    // ── Background-thread launchers ─────────────────────────────────────────

    fn do_start(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        let cfg_fallback = self.config.clone();
        state.lock().unwrap().litellm_starting = true;
        ctx.request_repaint();
        thread::spawn(move || {
            let cfg = AppConfig::load(&config_path()).unwrap_or(cfg_fallback);
            let result = process::start(&cfg, false);
            let mut s = state.lock().unwrap();
            s.litellm_starting = false;
            if let Err(e) = result {
                s.console.push_line(format!("✗ Start error: {e}"));
            }
            drop(s);
            ctx.request_repaint();
        });
    }

    fn do_stop(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        state.lock().unwrap().litellm_stopping = true;
        ctx.request_repaint();
        thread::spawn(move || {
            let _ = process::stop();
            state.lock().unwrap().litellm_stopping = false;
            ctx.request_repaint();
        });
    }

    fn do_restart(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        let cfg_fallback = self.config.clone();
        state.lock().unwrap().litellm_stopping = true;
        ctx.request_repaint();
        thread::spawn(move || {
            let cfg = AppConfig::load(&config_path()).unwrap_or(cfg_fallback);
            let _ = process::restart(&cfg);
            state.lock().unwrap().litellm_stopping = false;
            ctx.request_repaint();
        });
    }

    fn do_setup(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.setup_in_progress = true;
            s.console.push_line("── Starting setup ──".to_string());
        }
        ctx.request_repaint();
        thread::spawn(move || {
            let stdin_slot = state.lock().unwrap().console.stdin_slot();
            let state_log = Arc::clone(&state);
            let ctx_log = ctx.clone();
            let result = setup::run_setup_logged(false, &stdin_slot, move |msg: String| {
                state_log.lock().unwrap().console.push_line(msg);
                ctx_log.request_repaint();
            });
            let mut s = state.lock().unwrap();
            s.setup_in_progress = false;
            s.setup_ready = setup::is_ready();
            if let Err(e) = result {
                s.console.push_line(format!("✗ Setup failed: {e}"));
            } else {
                s.console.push_line("✓ Setup complete — you can now start LiteLLM.".to_string());
            }
            // Re-run component check so the repair banner updates
            drop(s);
            start_component_check(Arc::clone(&state), ctx.clone());
            ctx.request_repaint();
        });
    }

    fn do_repair(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.setup_in_progress = true;
            s.console.push_line("── Repairing missing components ──".to_string());
        }
        ctx.request_repaint();
        thread::spawn(move || {
            let stdin_slot = state.lock().unwrap().console.stdin_slot();
            let state_log = Arc::clone(&state);
            let ctx_log = ctx.clone();
            let result = setup::repair_missing(&stdin_slot, move |msg: String| {
                state_log.lock().unwrap().console.push_line(msg);
                ctx_log.request_repaint();
            });
            let mut s = state.lock().unwrap();
            s.setup_in_progress = false;
            s.setup_ready = setup::is_ready();
            if let Err(e) = result {
                s.console.push_line(format!("✗ Repair failed: {e}"));
            } else {
                s.console.push_line("✓ Repair complete.".to_string());
            }
            drop(s);
            start_component_check(Arc::clone(&state), ctx.clone());
            ctx.request_repaint();
        });
    }

    fn do_delete(&self, ctx: egui::Context, model: &ModelUiState) {
        let state = Arc::clone(&self.state);
        let model_name = model.name.clone();
        let ollama_tag = model.ollama_model.clone();
        let ollama_base = model.ollama_base.clone();

        // Check if currently loaded in VRAM
        let is_loaded = self.state.lock().unwrap().ollama_loaded.iter()
            .any(|l| ollama::tag_matches(&l.name, &ollama_tag));

        {
            let mut s = state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == model_name) {
                m.status = ModelStatus::Deleting;
            }
        }
        ctx.request_repaint();

        thread::spawn(move || {
            // Evict from GPU before deleting
            if is_loaded {
                let _ = ollama::unload_model(&ollama_base, &ollama_tag);
                thread::sleep(Duration::from_millis(800));
            }

            let result = ollama::delete_model(&ollama_base, &ollama_tag);
            let mut s = state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == model_name) {
                m.status = match result {
                    Ok(()) => ModelStatus::NotFound,
                    Err(e) => ModelStatus::PullError(format!("Delete failed: {e}")),
                };
            }
            drop(s);
            ctx.request_repaint();
        });
    }

    fn do_pull(&self, ctx: egui::Context, model: &ModelUiState) {
        self.do_pull_spec(
            ctx,
            model.name.clone(),
            model.ollama_model.clone(),
            model.ollama_base.clone(),
        );
    }

    fn do_pull_spec(
        &self,
        ctx: egui::Context,
        model_name: String,
        ollama_tag: String,
        ollama_base: String,
    ) {
        let req = PullRequest { model_name, ollama_tag, ollama_base };
        let mut s = self.state.lock().unwrap();
        if s.active_pull_name.is_some() {
            s.pull_queue.push_back(req);
        } else {
            drop(s);
            start_pull_thread(Arc::clone(&self.state), ctx, req);
        }
    }

    fn do_add_model(&mut self, ctx: egui::Context, model_name: String, tag: String) {
        let ollama_tag = format!("{}:{}", model_name, tag);
        if already_configured(&self.config, &ollama_tag) {
            return;
        }

        let base_name = if model_name.starts_with("hf.co/") {
            ollama::hf_short_name(model_name.trim_start_matches("hf.co/"))
        } else {
            model_name.clone()
        };
        let display_name = if !self.config.models.iter().any(|m| m.name == base_name) {
            base_name
        } else {
            format!("{}-{}", base_name, tag)
        };

        self.config.models.push(ModelConfig {
            name: display_name.clone(),
            ollama_model: ollama_tag.clone(),
            ollama_base: OLLAMA_DEFAULT_BASE.to_string(),
            description: String::new(),
            size_hint: String::new(),
        });
        if let Err(e) = self.config.save(&config_path()) {
            eprintln!("Failed to save config: {e}");
            return;
        }

        {
            let mut s = self.state.lock().unwrap();
            s.models.push(ModelUiState {
                name: display_name.clone(),
                ollama_model: ollama_tag.clone(),
                description: String::new(),
                ollama_base: OLLAMA_DEFAULT_BASE.to_string(),
                size_hint: String::new(),
                status: ModelStatus::Pulling {
                    fraction: 0.0,
                    text: "Preparing…".to_string(),
                },
                size_bytes: 0,
                digest: String::new(),
                update_available: None,
                update_check_started: false,
                available_tags: None,
                tags_loading: true,
            });
        }

        self.do_pull_spec(ctx.clone(), display_name.clone(), ollama_tag, OLLAMA_DEFAULT_BASE.to_string());

        // Fetch tags for the new model in the background so size pills appear
        // after the download finishes without requiring a restart.
        {
            let state2 = Arc::clone(&self.state);
            let ctx2 = ctx.clone();
            let family = model_name.clone();
            let dname = display_name.clone();
            thread::spawn(move || {
                let tags = ollama::list_registry_tags(&family).unwrap_or_default();
                let description = ollama::fetch_model_description(&family).unwrap_or_default();
                let mut s = state2.lock().unwrap();
                if let Some(m) = s.models.iter_mut().find(|m| m.name == dname) {
                    m.available_tags = Some(tags);
                    m.tags_loading = false;
                    if m.description.is_empty() && !description.is_empty() {
                        m.description = description;
                    }
                }
                drop(s);
                ctx2.request_repaint();
            });
        }

        let is_running = self.state.lock().unwrap().litellm_pid_alive;
        if is_running {
            self.do_restart(ctx);
        }
    }

    fn do_switch_size(
        &mut self,
        ctx: egui::Context,
        display_name: String,
        old_ollama_model: String,
        new_ollama_model: String,
    ) {
        // Update config
        if let Some(m) = self.config.models.iter_mut().find(|m| m.name == display_name) {
            m.ollama_model = new_ollama_model.clone();
            m.size_hint = String::new();
        }
        let _ = self.config.save(&config_path());

        // Update GuiState
        {
            let mut s = self.state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == display_name) {
                m.ollama_model = new_ollama_model.clone();
                m.size_hint = String::new();
                m.status = ModelStatus::Pulling {
                    fraction: 0.0,
                    text: "Switching size…".to_string(),
                };
            }
        }
        ctx.request_repaint();

        let is_loaded = self.state.lock().unwrap().ollama_loaded.iter()
            .any(|l| ollama::tag_matches(&l.name, &old_ollama_model));

        let ollama_base = self.state.lock().unwrap().models.iter()
            .find(|m| m.name == display_name)
            .map(|m| m.ollama_base.clone())
            .unwrap_or_else(|| OLLAMA_DEFAULT_BASE.to_string());

        let state = Arc::clone(&self.state);
        let name = display_name.clone();
        let new_model = new_ollama_model.clone();
        let ctx_for_restart = ctx.clone();

        thread::spawn(move || {
            // 1. Evict old model if loaded
            if is_loaded {
                let _ = ollama::unload_model(&ollama_base, &old_ollama_model);
                thread::sleep(Duration::from_millis(800));
            }

            // 2. Delete old model (ignore error if not downloaded)
            let _ = ollama::delete_model(&ollama_base, &old_ollama_model);

            // 3. Pull the new size
            let name_cb = name.clone();
            let state_cb = Arc::clone(&state);
            let ctx_cb = ctx.clone();

            let cancel = std::sync::atomic::AtomicBool::new(false);
            let result = ollama::pull_model(&ollama_base, &new_model, &cancel, move |frac, text: &str| {
                let mut s = state_cb.lock().unwrap();
                if let Some(m) = s.models.iter_mut().find(|m| m.name == name_cb) {
                    m.status = ModelStatus::Pulling {
                        fraction: frac,
                        text: text.to_string(),
                    };
                }
                drop(s);
                ctx_cb.request_repaint();
            });

            let mut s = state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == name) {
                m.status = match result {
                    Ok(()) => ModelStatus::Available,
                    Err(e) => ModelStatus::PullError(e.to_string()),
                };
            }
            drop(s);
            ctx.request_repaint();
        });

        // Restart LiteLLM so the config change propagates
        let is_running = self.state.lock().unwrap().litellm_pid_alive;
        if is_running {
            self.do_restart(ctx_for_restart);
        }
    }

    fn draw_mcp_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(RichText::new("MCP Servers").size(16.0).strong())
            .default_open(!self.config.mcp_servers.is_empty())
            .show(ui, |ui| {
                ui.add_space(4.0);

                // List existing servers
                let servers: Vec<crate::config::McpServerConfig> = self.config.mcp_servers.clone();
                if servers.is_empty() {
                    ui.label(RichText::new("No MCP servers configured.").weak().small());
                } else {
                    for server in &servers {
                        ui.push_id(&server.name, |ui| {
                            ui.group(|ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&server.name).strong());
                                    if let Some(url) = &server.url {
                                        ui.label(RichText::new(format!("HTTP  {url}")).monospace().small().weak());
                                    } else if let Some(cmd) = &server.command {
                                        let args_str = server.args.join(" ");
                                        ui.label(
                                            RichText::new(format!("stdio  {cmd}  {args_str}"))
                                                .monospace()
                                                .small()
                                                .weak(),
                                        );
                                    }
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui.small_button("Remove").clicked() {
                                            self.state.lock().unwrap().pending_remove_mcp =
                                                Some(server.name.clone());
                                        }
                                    });
                                });
                            });
                        });
                        ui.add_space(4.0);
                    }
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);

                // Add-server form
                ui.label(RichText::new("Add MCP Server").strong().small());
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.label("Name:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.mcp_new_name)
                            .hint_text("e.g. sharepoint")
                            .desired_width(180.0),
                    );
                    ui.add_space(12.0);
                    ui.label("Transport:");
                    ui.selectable_value(&mut self.mcp_new_transport, McpTransport::Http, "HTTP");
                    ui.selectable_value(&mut self.mcp_new_transport, McpTransport::Stdio, "stdio");
                });

                ui.add_space(4.0);

                match self.mcp_new_transport {
                    McpTransport::Http => {
                        ui.horizontal(|ui| {
                            ui.label("URL:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.mcp_new_url)
                                    .hint_text("http://localhost:8080/mcp")
                                    .desired_width(320.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                        });
                    }
                    McpTransport::Stdio => {
                        ui.horizontal(|ui| {
                            ui.label("Command:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.mcp_new_command)
                                    .hint_text("/usr/local/bin/my-mcp-server")
                                    .desired_width(280.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                        });
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.label("Args:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.mcp_new_args)
                                    .hint_text("--root /home/user  (space-separated)")
                                    .desired_width(280.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                        });
                    }
                }

                ui.add_space(6.0);

                let can_add = !self.mcp_new_name.trim().is_empty()
                    && match self.mcp_new_transport {
                        McpTransport::Http => !self.mcp_new_url.trim().is_empty(),
                        McpTransport::Stdio => !self.mcp_new_command.trim().is_empty(),
                    };

                if ui.add_enabled(can_add, egui::Button::new("Add Server")).clicked() {
                    let name = self.mcp_new_name.trim().to_string();
                    if self.config.mcp_servers.iter().any(|m| m.name == name) {
                        self.mcp_add_error = Some(format!("Server '{name}' already exists."));
                    } else {
                        let server = match self.mcp_new_transport {
                            McpTransport::Http => McpServerConfig {
                                name: name.clone(),
                                url: Some(self.mcp_new_url.trim().to_string()),
                                command: None,
                                args: vec![],
                                env: std::collections::HashMap::new(),
                            },
                            McpTransport::Stdio => McpServerConfig {
                                name: name.clone(),
                                url: None,
                                command: Some(self.mcp_new_command.trim().to_string()),
                                args: self.mcp_new_args
                                    .split_whitespace()
                                    .map(|s| s.to_string())
                                    .collect(),
                                env: std::collections::HashMap::new(),
                            },
                        };
                        self.do_add_mcp_server(name, server);
                        self.mcp_new_name.clear();
                        self.mcp_new_url.clear();
                        self.mcp_new_command.clear();
                        self.mcp_new_args.clear();
                        self.mcp_add_error = None;
                    }
                }

                if let Some(err) = &self.mcp_add_error {
                    ui.add_space(4.0);
                    ui.colored_label(Color32::LIGHT_RED, err);
                }
            });
    }

    fn do_add_mcp_server(&mut self, _name: String, server: McpServerConfig) {
        self.config.mcp_servers.push(server);
        if let Err(e) = self.config.save(&config_path()) {
            eprintln!("Failed to save config: {e}");
        }
    }

    fn do_remove_mcp_server(&mut self, name: String) {
        self.config.mcp_servers.retain(|m| m.name != name);
        if let Err(e) = self.config.save(&config_path()) {
            eprintln!("Failed to save config: {e}");
        }
    }

    fn do_remove_model(&mut self, name: String) {
        self.config.models.retain(|m| m.name != name);
        let _ = self.config.save(&config_path());
        let mut s = self.state.lock().unwrap();
        s.models.retain(|m| m.name != name);
    }

    // ── Settings window ───────────────────────────────────────────────────────

    fn draw_settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("⚙  Settings")
            .open(&mut open)
            .resizable(true)
            .min_width(480.0)
            .min_height(300.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Components, "Components");
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Server, "Server");
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Advanced, "Advanced");
                });
                ui.separator();
                ui.add_space(4.0);

                match self.settings_tab {
                    SettingsTab::Components => self.draw_settings_components(ui, ctx),
                    SettingsTab::Server => self.draw_settings_server(ui, ctx),
                    SettingsTab::Advanced => self.draw_settings_advanced(ui),
                }
            });
        self.show_settings = open;
    }

    fn draw_settings_components(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let health = self.state.lock().unwrap().install_health.clone();

        ui.horizontal(|ui| {
            ui.label(RichText::new("Component Status").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Check All").clicked() {
                    // Re-run the component check
                    start_component_check(Arc::clone(&self.state), ctx.clone());
                    self.state.lock().unwrap().repair_dismissed = false;
                }
                if ui.button("Repair Missing").clicked() {
                    self.do_repair(ctx.clone());
                    self.state.lock().unwrap().repair_dismissed = true;
                }
            });
        });
        ui.add_space(6.0);

        if let Some(health) = &health {
            let rows: &[(&str, &setup::ComponentInfo, bool)] = &[
                ("uv", &health.uv, true),
                ("Python venv", &health.venv_python, true),
                ("LiteLLM", &health.litellm, true),
                ("Ollama", &health.ollama, false),
            ];
            egui::Grid::new("components_grid")
                .num_columns(4)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    // Header row
                    ui.label(RichText::new("Component").strong().small());
                    ui.label(RichText::new("Status").strong().small());
                    ui.label(RichText::new("Version").strong().small());
                    ui.label(RichText::new("Action").strong().small());
                    ui.end_row();

                    for (name, info, required) in rows {
                        ui.label(RichText::new(*name).small());
                        if info.is_ok {
                            ui.label(RichText::new("✓ OK").color(Color32::GREEN).small());
                        } else if *required {
                            ui.label(RichText::new("✗ Missing").color(Color32::LIGHT_RED).small());
                        } else {
                            ui.label(RichText::new("! Missing").color(Color32::YELLOW).small());
                        }
                        let ver = if info.version.is_empty() { "—" } else { &info.version };
                        ui.label(RichText::new(ver).monospace().small().weak());
                        if !info.is_ok && ui.small_button("Reinstall").clicked() {
                            self.do_repair(ctx.clone());
                        }
                        ui.end_row();
                    }
                });
        } else {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label("Checking components…");
            });
        }

        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Reinstall runs only missing components and streams output to the console.",
            )
            .weak()
            .small(),
        );
    }

    fn draw_settings_server(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // API Key
        ui.label(RichText::new("API Key").strong().small());
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "This is the LiteLLM master_key.  Use it as the Bearer token in API \
                 requests and as the password for the /ui admin panel.",
            )
            .small()
            .weak(),
        );
        ui.add_space(4.0);

        let key = self.config.server.api_key.clone();
        let display = if self.key_revealed {
            key.clone()
        } else {
            format!("{}…", &key[..8.min(key.len())])
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(&display).monospace());
            if ui
                .button(if self.key_revealed { "Hide" } else { "Reveal" })
                .clicked()
            {
                self.key_revealed = !self.key_revealed;
            }
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(key.clone());
            }
        });
        ui.add_space(4.0);
        let running = self.state.lock().unwrap().litellm_pid_alive;
        if ui
            .button("Regenerate Key")
            .on_hover_text(if running {
                "Generates a new key, saves config, and restarts LiteLLM"
            } else {
                "Generates a new key and saves config"
            })
            .clicked()
        {
            self.do_regenerate_key(ctx.clone());
        }

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(6.0);

        // Database URL
        ui.label(RichText::new("Database URL").strong().small());
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.db_url)
                    .hint_text(
                        "postgresql://user:pass@localhost/litellm  or  sqlite:///path/litellm.db",
                    )
                    .desired_width(360.0)
                    .font(egui::TextStyle::Monospace),
            );
            if resp.lost_focus() && !self.db_url.is_empty() {
                self.save_db_url();
            }
            if ui
                .add_enabled(!self.db_url.is_empty(), egui::Button::new("Save"))
                .clicked()
            {
                self.save_db_url();
            }
        });
        ui.horizontal(|ui| {
            ui.label(RichText::new("Quick:").small().weak());
            let sqlite_url = format!("sqlite:///{}", data_dir().join("litellm.db").display());
            if ui
                .small_button("Use local SQLite")
                .on_hover_text(format!(
                    "Fills in {sqlite_url}\nEnables usage stats; virtual keys require PostgreSQL"
                ))
                .clicked()
            {
                self.db_url = sqlite_url;
                self.save_db_url();
            }
        });
    }

    fn draw_settings_advanced(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Advanced").strong().small());
        ui.add_space(4.0);
        ui.label(
            RichText::new("Additional options will appear here in a future release.")
                .weak()
                .small(),
        );

        ui.add_space(12.0);
        let log_path = data_dir().join("llm-manager.log");
        ui.horizontal(|ui| {
            ui.label(RichText::new("App log:").small().weak());
            ui.label(RichText::new(log_path.display().to_string()).monospace().small().weak());
            if ui.small_button("Open folder").clicked() {
                let _ = open::that(data_dir());
            }
        });
        ui.add_space(4.0);
        let config_p = config_path();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Config:").small().weak());
            ui.label(RichText::new(config_p.display().to_string()).monospace().small().weak());
        });
    }

    // ── Observability ─────────────────────────────────────────────────────────

    fn draw_ollama_error_banner(&self, ui: &mut egui::Ui) {
        let banner = self.state.lock().unwrap().ollama_error_banner.clone();
        if let Some(msg) = banner {
            ui.add_space(4.0);
            egui::Frame::new()
                .fill(Color32::from_rgb(80, 30, 30))
                .inner_margin(egui::Margin::symmetric(8, 6))
                .corner_radius(egui::CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("⚠").color(Color32::LIGHT_RED));
                        ui.label(RichText::new(&msg).color(Color32::LIGHT_RED).small());
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("×").clicked() {
                                self.state.lock().unwrap().ollama_error_banner = None;
                            }
                        });
                    });
                });
            ui.add_space(4.0);
        }
    }

    /// The always-visible resizable console panel at the bottom of the window.
    /// Displays unified output from setup, repair, and the LiteLLM log tail.
    /// The input bar at the bottom forwards user text to the active subprocess stdin.
    fn draw_console_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // Header row: title, line count, filter controls, clear button
        ui.horizontal(|ui| {
            let line_count = self.state.lock().unwrap().console.line_count();
            ui.label(RichText::new("Console").strong().small());
            if line_count > 0 {
                ui.label(RichText::new(format!("({line_count})")).weak().small());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Clear").clicked() {
                    self.state.lock().unwrap().console.clear();
                }
                if !self.log_model_filter.is_empty() && ui.small_button("×").clicked() {
                    self.log_model_filter.clear();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.log_model_filter)
                        .hint_text("filter…")
                        .desired_width(110.0)
                        .font(egui::TextStyle::Monospace),
                );
                ui.label(RichText::new("Filter:").small());
                ui.separator();
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Error, "ERR");
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Warning, "WRN");
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Info, "INFO");
                ui.selectable_value(&mut self.log_level_filter, LogLevel::All, "All");
                ui.label(RichText::new("Level:").small());
            });
        });

        ui.separator();

        // Reserve space for the input bar at the bottom
        let input_bar_height = 26.0;
        let scroll_height = (ui.available_height() - input_bar_height - 4.0).max(40.0);

        // Collect + filter lines while holding the lock as briefly as possible
        let level_filter = self.log_level_filter.clone();
        let model_filter = self.log_model_filter.to_lowercase();

        let lines: Vec<(String, Color32)> = {
            let s = self.state.lock().unwrap();
            s.console
                .lines()
                .filter(|line| {
                    let level = stats::classify_level(line);
                    let level_ok = match level_filter {
                        LogLevel::All => true,
                        LogLevel::Info => level == "INFO",
                        LogLevel::Warning => level == "WARNING",
                        LogLevel::Error => level == "ERROR",
                    };
                    let model_ok = model_filter.is_empty()
                        || line.to_lowercase().contains(&model_filter);
                    level_ok && model_ok
                })
                .map(|line| {
                    let color = match stats::classify_level(line) {
                        "ERROR" => Color32::from_rgb(220, 80, 80),
                        "WARNING" => Color32::from_rgb(210, 160, 50),
                        _ => Color32::from_rgb(160, 160, 165),
                    };
                    (line.clone(), color)
                })
                .collect()
        };

        egui::ScrollArea::vertical()
            .id_salt("console_scroll")
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if lines.is_empty() {
                    ui.label(
                        RichText::new("No output yet.")
                            .weak()
                            .small()
                            .italics(),
                    );
                } else {
                    for (line, color) in &lines {
                        ui.label(
                            RichText::new(line.as_str())
                                .monospace()
                                .size(10.5)
                                .color(*color),
                        );
                    }
                }
            });

        // stdin input bar
        ui.add_space(2.0);
        let stdin_active = self.state.lock().unwrap().console.stdin_active();
        ui.horizontal(|ui| {
            let hint = if stdin_active {
                "Type response and press Enter…"
            } else {
                "No active subprocess"
            };
            let resp = ui.add_enabled(
                stdin_active,
                egui::TextEdit::singleline(&mut self.console_input)
                    .hint_text(hint)
                    .desired_width(ui.available_width() - 56.0)
                    .font(egui::TextStyle::Monospace),
            );
            // Send on Enter (single-line TextEdit loses focus on Enter)
            if stdin_active
                && resp.lost_focus()
                && ctx.input(|i| i.key_pressed(egui::Key::Enter))
            {
                let line = std::mem::take(&mut self.console_input);
                self.state.lock().unwrap().console.send_input(line);
                resp.request_focus();
            }
            if ui
                .add_enabled(stdin_active, egui::Button::new("Send"))
                .clicked()
            {
                let line = std::mem::take(&mut self.console_input);
                self.state.lock().unwrap().console.send_input(line);
            }
        });
    }

    /// Amber banner shown when the startup component check finds something missing.
    /// Disappears once all components pass or the user dismisses it.
    fn draw_repair_banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (health, dismissed) = {
            let s = self.state.lock().unwrap();
            (s.install_health.clone(), s.repair_dismissed)
        };
        let Some(health) = health else { return };
        if dismissed { return; }
        let missing = health.missing();
        if missing.is_empty() { return; }

        let msg = format!("Missing: {}", missing.join(", "));
        egui::Frame::new()
            .fill(Color32::from_rgb(90, 60, 10))
            .inner_margin(egui::Margin::symmetric(8, 6))
            .corner_radius(egui::CornerRadius::same(4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("⚠").color(Color32::from_rgb(255, 180, 30)));
                    ui.label(
                        RichText::new(format!("Incomplete installation — {msg}"))
                            .color(Color32::from_rgb(255, 210, 100))
                            .small(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("×").on_hover_text("Dismiss until next launch").clicked() {
                            self.state.lock().unwrap().repair_dismissed = true;
                        }
                        if ui.button("Repair Now").clicked() {
                            self.do_repair(ctx.clone());
                            self.state.lock().unwrap().repair_dismissed = true;
                        }
                        if ui.small_button("⚙  Settings").clicked() {
                            self.show_settings = true;
                            self.settings_tab = SettingsTab::Components;
                        }
                    });
                });
            });
        ui.add_space(4.0);
    }

    fn do_regenerate_key(&mut self, ctx: egui::Context) {
        self.config.server.api_key = crate::config::generate_api_key();
        self.key_revealed = false;
        if let Err(e) = self.config.save(&config_path()) {
            eprintln!("Failed to save config after key rotation: {e}");
            return;
        }
        if self.state.lock().unwrap().litellm_pid_alive {
            self.do_restart(ctx);
        }
    }

    fn do_unload(&self, ctx: egui::Context, ollama_model: String) {
        let ollama_base = self.state.lock().unwrap().models.iter()
            .find(|m| m.ollama_model == ollama_model)
            .map(|m| m.ollama_base.clone())
            .unwrap_or_else(|| OLLAMA_DEFAULT_BASE.to_string());

        thread::spawn(move || {
            let _ = ollama::unload_model(&ollama_base, &ollama_model);
            ctx.request_repaint();
        });
    }

    // ── HuggingFace Hub ─────────────────────────────────────────────────────

    fn draw_hf_section(
        &self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        gpu_info: &Option<gpu::GpuInfo>,
    ) {
        let gpu_total_mb = gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(u64::MAX);

        let (busy, error, search_results, popular, popular_loaded) = {
            let s = self.state.lock().unwrap();
            (
                s.hf_search_busy,
                s.hf_search_error.clone(),
                s.hf_search_results.clone(),
                s.hf_popular.clone(),
                s.hf_popular_loaded,
            )
        };

        egui::CollapsingHeader::new(
            RichText::new("HuggingFace Hub  (GGUF)").strong().small(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);

            // ── Search bar ──────────────────────────────────────────────────
            {
                let mut s = self.state.lock().unwrap();
                ui.horizontal(|ui| {
                    let te = ui.add(
                        egui::TextEdit::singleline(&mut s.hf_search_query)
                            .hint_text("e.g. llama, qwen, mistral…")
                            .desired_width(240.0),
                    );
                    let enter = te.lost_focus()
                        && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let clicked = ui
                        .add_enabled(
                            !busy && !s.hf_search_query.is_empty(),
                            egui::Button::new("Search HF"),
                        )
                        .clicked();
                    if (enter || clicked) && !s.hf_search_query.is_empty() {
                        s.hf_search_trigger = true;
                    }
                    if busy {
                        ui.add(egui::Spinner::new());
                    }
                });
            }

            let trigger = {
                let mut s = self.state.lock().unwrap();
                let t = s.hf_search_trigger;
                s.hf_search_trigger = false;
                t
            };
            if trigger {
                let q = self.state.lock().unwrap().hf_search_query.clone();
                self.do_hf_search_bg(ctx.clone(), q);
            }

            if let Some(err) = &error {
                ui.colored_label(Color32::LIGHT_RED, format!("Search failed: {err}"));
            }

            if !search_results.is_empty() {
                ui.add_space(4.0);
                for entry in &search_results {
                    self.draw_hf_card(ui, entry, gpu_info);
                    ui.add_space(4.0);
                }
                ui.separator();
                ui.add_space(4.0);
            }

            // ── Popular GGUF models ──────────────────────────────────────────
            ui.label(
                RichText::new("Popular GGUF models that fit your GPU")
                    .small()
                    .weak(),
            );
            ui.add_space(4.0);

            if popular.is_empty() && !popular_loaded {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.label(RichText::new("Loading…").small().weak());
                });
                return;
            }

            let fitting: Vec<&HfResultEntry> = popular
                .iter()
                .filter(|e| {
                    let prefix = format!("hf.co/{}", e.model.model_id);
                    if self.config.models.iter().any(|m| m.ollama_model.starts_with(&prefix)) {
                        return false;
                    }
                    match &e.files {
                        Some(files) if !files.is_empty() => files
                            .iter()
                            .any(|f| (f.size_gb() * 1024.0) as u64 <= gpu_total_mb),
                        Some(_) => false, // files loaded but none fit
                        None => true,     // still loading
                    }
                })
                .take(8)
                .collect();

            for entry in fitting {
                self.draw_hf_card(ui, entry, gpu_info);
                ui.add_space(4.0);
            }
        });
    }

    fn draw_hf_card(
        &self,
        ui: &mut egui::Ui,
        entry: &HfResultEntry,
        gpu_info: &Option<gpu::GpuInfo>,
    ) {
        let gpu_total_mb = gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(u64::MAX);
        let hf_prefix = format!("hf.co/{}", entry.model.model_id);
        let short_name = ollama::hf_short_name(&entry.model.model_id);
        let username = entry.model.model_id.split('/').next().unwrap_or("");

        // Best auto-download target: largest GPU-fitting file; fallback smallest (CPU)
        let auto_target: Option<(String, f32, bool)> =
            entry.files.as_ref().and_then(|files| {
                if files.is_empty() {
                    return None;
                }
                if let Some(f) = files
                    .iter()
                    .filter(|f| (f.size_gb() * 1024.0) as u64 <= gpu_total_mb)
                    .max_by_key(|f| f.size_bytes)
                {
                    return Some((f.quant_label(), f.size_gb(), false));
                }
                files
                    .iter()
                    .min_by_key(|f| f.size_bytes)
                    .map(|f| (f.quant_label(), f.size_gb(), true))
            });

        let any_configured = self.config.models.iter()
            .any(|m| m.ollama_model.starts_with(&hf_prefix));

        ui.push_id(&entry.model.model_id, |ui| {
            ui.group(|ui| {
                ui.set_width(ui.available_width());

                // ── Row 1: name | size + Download button ────────────────────
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&short_name).strong());
                    ui.label(
                        RichText::new(format!("by {username}"))
                            .small()
                            .weak(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        match &auto_target {
                            Some((quant, size_gb, is_cpu_only)) => {
                                let btn = if any_configured {
                                    "✓ Added"
                                } else if *is_cpu_only {
                                    "Download (CPU)"
                                } else {
                                    "Download"
                                };
                                if ui
                                    .add_enabled(!any_configured, egui::Button::new(btn))
                                    .clicked()
                                {
                                    if *is_cpu_only {
                                        self.state.lock().unwrap().pending_cpu_warning =
                                            Some((hf_prefix.clone(), quant.clone()));
                                    } else {
                                        self.state.lock().unwrap().pending_add =
                                            Some((hf_prefix.clone(), quant.clone()));
                                    }
                                }
                                ui.label(
                                    RichText::new(format!("~{size_gb:.1} GB"))
                                        .color(Color32::from_rgb(160, 160, 170)),
                                );
                            }
                            None => {
                                if entry.files_loading {
                                    ui.add(egui::Spinner::new().size(14.0));
                                }
                            }
                        }
                    });
                });

                // ── Row 2: download count ────────────────────────────────────
                if entry.model.downloads > 0 {
                    ui.label(
                        RichText::new(format!(
                            "{} downloads",
                            ollama::format_downloads(entry.model.downloads)
                        ))
                        .small()
                        .color(Color32::from_rgb(120, 120, 135)),
                    );
                }

                // ── Row 3: quant pills ───────────────────────────────────────
                if let Some(files) = &entry.files {
                    if !files.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for file in files.iter().take(10) {
                                let quant = file.quant_label();
                                let fits = (file.size_gb() * 1024.0) as u64 <= gpu_total_mb;
                                let too_large = gpu_info.is_some() && !fits;
                                let ollama_tag = format!("{}:{}", hf_prefix, quant);
                                let added = already_configured(&self.config, &ollama_tag);
                                if added {
                                    pill(ui, &quant, false)
                                        .on_hover_text("Already in your configured models");
                                } else {
                                    let (resp, clicked) = pill_button(ui, &quant, too_large);
                                    if too_large {
                                        resp.on_hover_text(format!(
                                            "~{:.1} GB — too large for GPU, will run on CPU",
                                            file.size_gb()
                                        ));
                                    } else {
                                        resp.on_hover_text(format!(
                                            "~{:.1} GB — click to add",
                                            file.size_gb()
                                        ));
                                    }
                                    if clicked {
                                        if too_large {
                                            self.state.lock().unwrap().pending_cpu_warning =
                                                Some((hf_prefix.clone(), quant));
                                        } else {
                                            self.state.lock().unwrap().pending_add =
                                                Some((hf_prefix.clone(), quant));
                                        }
                                    }
                                }
                            }
                        });
                    }
                } else if entry.files_loading {
                    ui.add_space(4.0);
                    ui.add(egui::Spinner::new().size(12.0));
                }
            });
        });
    }

    fn do_hf_search_bg(&self, ctx: egui::Context, query: String) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.hf_search_busy = true;
            s.hf_search_error = None;
            s.hf_search_results.clear();
        }
        ctx.request_repaint();
        thread::spawn(move || {
            match ollama::search_hf_gguf(&query) {
                Ok(models) => {
                    let entries: Vec<HfResultEntry> = models
                        .into_iter()
                        .take(8)
                        .map(|m| HfResultEntry { model: m, files: None, files_loading: true })
                        .collect();
                    let count = entries.len();
                    {
                        let mut s = state.lock().unwrap();
                        s.hf_search_results = entries;
                        s.hf_search_busy = false;
                    }
                    ctx.request_repaint();
                    fetch_hf_files_parallel(&state, &ctx, count, HfFetchTarget::Search);
                }
                Err(e) => {
                    let mut s = state.lock().unwrap();
                    s.hf_search_busy = false;
                    s.hf_search_error = Some(e.to_string());
                    drop(s);
                    ctx.request_repaint();
                }
            }
        });
    }

    fn do_search_bg(&self, ctx: egui::Context, query: String) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.search_busy = true;
            s.search_error = None;
            s.search_results.clear();
        }
        ctx.request_repaint();

        thread::spawn(move || {
            match ollama::search_registry(&query) {
                Ok(models) => {
                    let entries: Vec<SearchResultEntry> = models
                        .into_iter()
                        .take(8)
                        .map(|m| SearchResultEntry {
                            model: m,
                            tags: None,
                            tags_loading: true,
                            registry_available: None,
                        })
                        .collect();
                    let count = entries.len();
                    {
                        let mut s = state.lock().unwrap();
                        s.search_results = entries;
                        s.search_busy = false;
                    }
                    ctx.request_repaint();
                    fetch_tags_parallel(&state, &ctx, count, FetchTarget::Search);
                }
                Err(e) => {
                    let mut s = state.lock().unwrap();
                    s.search_busy = false;
                    s.search_error = Some(e.to_string());
                    drop(s);
                    ctx.request_repaint();
                }
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Tag parallel fetch
// ---------------------------------------------------------------------------

enum FetchTarget {
    Search,
    Popular,
}

fn fetch_tags_parallel(state: &Arc<Mutex<GuiState>>, ctx: &egui::Context, count: usize, target: FetchTarget) {
    let popular = matches!(target, FetchTarget::Popular);
    for idx in 0..count {
        let state2 = Arc::clone(state);
        let ctx2 = ctx.clone();
        let model_name = {
            let s = state.lock().unwrap();
            let list = if popular { &s.popular_results } else { &s.search_results };
            list.get(idx).map(|e| e.model.name.clone()).unwrap_or_default()
        };
        thread::spawn(move || {
            let tags = ollama::list_registry_tags(&model_name).unwrap_or_default();
            let description = ollama::fetch_model_description(&model_name).unwrap_or_default();
            // If tags page returned nothing, verify the manifest exists in the registry.
            // Tags-page scraping fails for JS-rendered pages; the manifest check is authoritative.
            let available = if tags.is_empty() {
                ollama::check_registry_available(&model_name)
            } else {
                Some(true)
            };
            let mut s = state2.lock().unwrap();
            let list = if popular {
                &mut s.popular_results
            } else {
                &mut s.search_results
            };
            if let Some(entry) = list.get_mut(idx) {
                if entry.model.name == model_name {
                    entry.tags = Some(tags);
                    entry.tags_loading = false;
                    entry.registry_available = available;
                    if !description.is_empty() {
                        entry.model.description = description;
                    }
                }
            }
            drop(s);
            ctx2.request_repaint();
        });
    }
}

fn start_popular_fetch(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    let gpu_total_mb = state.lock().unwrap().gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(0);
    thread::spawn(move || {
        let models = ollama::list_popular_families(gpu_total_mb).unwrap_or_default();
        let entries: Vec<SearchResultEntry> = models
            .into_iter()
            .map(|m| SearchResultEntry { model: m, tags: None, tags_loading: true, registry_available: None })
            .collect();
        let count = entries.len();
        {
            let mut s = state.lock().unwrap();
            s.popular_results = entries;
            // Mark loaded immediately so cards render (with tag-spinners) right away
            s.popular_loaded = true;
        }
        ctx.request_repaint();
        // Fetch tags in parallel fire-and-forget threads; each repaints when done
        fetch_tags_parallel(&state, &ctx, count, FetchTarget::Popular);
    });
}

/// Fetch available registry tags for each configured model in the background.
fn start_model_tags_fetch(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    let model_info: Vec<(usize, String)> = {
        let s = state.lock().unwrap();
        s.models
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let family = m.ollama_model.split(':').next().unwrap_or(&m.name).to_string();
                (i, family)
            })
            .collect()
    };

    for (idx, family) in model_info {
        let state2 = Arc::clone(&state);
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let tags = ollama::list_registry_tags(&family).unwrap_or_default();
            let description = ollama::fetch_model_description(&family).unwrap_or_default();
            let mut s = state2.lock().unwrap();
            if let Some(m) = s.models.get_mut(idx) {
                m.available_tags = Some(tags);
                m.tags_loading = false;
                if m.description.is_empty() && !description.is_empty() {
                    m.description = description;
                }
            }
            drop(s);
            ctx2.request_repaint();
        });
    }
}

// ---------------------------------------------------------------------------
// HuggingFace file parallel fetch
// ---------------------------------------------------------------------------

enum HfFetchTarget {
    Search,
    Popular,
}

fn fetch_hf_files_parallel(
    state: &Arc<Mutex<GuiState>>,
    ctx: &egui::Context,
    count: usize,
    target: HfFetchTarget,
) {
    let popular = matches!(target, HfFetchTarget::Popular);
    for idx in 0..count {
        let state2 = Arc::clone(state);
        let ctx2 = ctx.clone();
        let model_id = {
            let s = state.lock().unwrap();
            let list = if popular { &s.hf_popular } else { &s.hf_search_results };
            list.get(idx).map(|e| e.model.model_id.clone()).unwrap_or_default()
        };
        thread::spawn(move || {
            let files = ollama::list_hf_repo_files(&model_id).unwrap_or_default();
            let mut s = state2.lock().unwrap();
            let list = if popular { &mut s.hf_popular } else { &mut s.hf_search_results };
            if let Some(entry) = list.get_mut(idx) {
                if entry.model.model_id == model_id {
                    entry.files = Some(files);
                    entry.files_loading = false;
                }
            }
            drop(s);
            ctx2.request_repaint();
        });
    }
}

fn start_hf_popular_fetch(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        let models = ollama::list_hf_popular_gguf().unwrap_or_default();
        let entries: Vec<HfResultEntry> = models
            .into_iter()
            .map(|m| HfResultEntry { model: m, files: None, files_loading: true })
            .collect();
        let count = entries.len();
        {
            let mut s = state.lock().unwrap();
            s.hf_popular = entries;
            s.hf_popular_loaded = true;
        }
        ctx.request_repaint();
        fetch_hf_files_parallel(&state, &ctx, count, HfFetchTarget::Popular);
    });
}

// (CPU polling is now handled via sysinfo inside start_status_polling)

// ---------------------------------------------------------------------------
// Download queue
// ---------------------------------------------------------------------------

/// Start a pull thread for `req`. When it finishes, automatically dequeues and
/// starts the next `PullRequest` in `GuiState::pull_queue`, if any.
fn start_pull_thread(state: Arc<Mutex<GuiState>>, ctx: egui::Context, req: PullRequest) {
    let cancel = Arc::new(AtomicBool::new(false));

    {
        let mut s = state.lock().unwrap();
        s.active_pull_name = Some(req.model_name.clone());
        s.active_cancel = Some(Arc::clone(&cancel));
        if let Some(m) = s.models.iter_mut().find(|m| m.name == req.model_name) {
            m.status = ModelStatus::Pulling {
                fraction: 0.0,
                text: "Preparing…".to_string(),
            };
        }
    }
    ctx.request_repaint();

    let cancel_thread = Arc::clone(&cancel);
    thread::spawn(move || {
        let name_cb = req.model_name.clone();
        let state_cb = Arc::clone(&state);
        let ctx_cb = ctx.clone();
        let cancel_progress = Arc::clone(&cancel_thread);

        let result = ollama::pull_model(
            &req.ollama_base,
            &req.ollama_tag,
            &cancel_thread,
            move |frac, text| {
                let mut s = state_cb.lock().unwrap();
                if let Some(m) = s.models.iter_mut().find(|m| m.name == name_cb) {
                    m.status = ModelStatus::Pulling {
                        fraction: frac,
                        text: text.to_string(),
                    };
                }
                drop(s);
                ctx_cb.request_repaint();
            },
        );

        let mut s = state.lock().unwrap();
        s.active_pull_name = None;
        s.active_cancel = None;
        let cancelled = cancel_progress.load(Ordering::Relaxed);
        if let Some(m) = s.models.iter_mut().find(|m| m.name == req.model_name) {
            m.status = match result {
                Ok(()) => ModelStatus::Available,
                Err(_) if cancelled => ModelStatus::NotFound,
                Err(e) => ModelStatus::PullError(e.to_string()),
            };
        }
        let next = s.pull_queue.pop_front();
        drop(s);

        if let Some(next_req) = next {
            start_pull_thread(state, ctx, next_req);
        } else {
            ctx.request_repaint();
        }
    });
}

// ---------------------------------------------------------------------------
// Background component health check
// ---------------------------------------------------------------------------

fn start_component_check(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        {
            let mut s = state.lock().unwrap();
            s.console.push_line("── Checking components ──".to_string());
            s.install_health = None; // clear while re-checking
        }
        ctx.request_repaint();

        let health = setup::component_status();

        let mut s = state.lock().unwrap();
        let rows: &[(&str, &setup::ComponentInfo)] = &[
            ("uv", &health.uv),
            ("Python venv", &health.venv_python),
            ("LiteLLM", &health.litellm),
            ("Ollama", &health.ollama),
        ];
        for (name, info) in rows {
            let mark = if info.is_ok { "✓" } else { "✗" };
            let ver = if info.version.is_empty() {
                "not found".to_string()
            } else {
                info.version.clone()
            };
            s.console.push_line(format!("  {mark} {name}: {ver}"));
        }
        s.install_health = Some(health);
        drop(s);
        ctx.request_repaint();
    });
}

// ---------------------------------------------------------------------------
// LiteLLM log tail + stats
// ---------------------------------------------------------------------------

fn start_log_tail(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        use std::fs::File;
        use std::io::{BufRead, BufReader, Seek, SeekFrom};

        let log_path = data_dir().join("litellm.log");
        let db_path = data_dir().join("llm_stats.db");

        // Open stats DB; if it fails, continue without stats.
        let db = stats::StatsDb::open(&db_path).ok();

        let mut last_offset: u64 = 0;

        // Initial read: seek to near the end of the file to show recent lines.
        if let Ok(mut file) = File::open(&log_path) {
            if let Ok(meta) = file.metadata() {
                let start = meta.len().saturating_sub(8192);
                let _ = file.seek(SeekFrom::Start(start));
            }
            let reader = BufReader::new(&file);
            let initial: Vec<String> = reader.lines().map_while(Result::ok).collect();
            last_offset = file.stream_position().unwrap_or(0);
            let mut s = state.lock().unwrap();
            for line in initial {
                s.console.push_line(line);
            }
        }

        // Poll loop: read new lines appended to the log file.
        loop {
            thread::sleep(Duration::from_secs(2));

            let Ok(mut file) = File::open(&log_path) else { continue };
            let Ok(meta) = file.metadata() else { continue };
            let file_len = meta.len();

            if file_len < last_offset {
                // File was rotated / truncated.
                last_offset = 0;
            }
            if file_len == last_offset {
                continue;
            }

            let _ = file.seek(SeekFrom::Start(last_offset));
            let reader = BufReader::new(&file);
            let mut new_lines: Vec<String> = Vec::new();
            for line in reader.lines().map_while(Result::ok) {
                new_lines.push(line);
            }
            last_offset = file.stream_position().unwrap_or(file_len);

            if new_lines.is_empty() {
                continue;
            }

            let mut s = state.lock().unwrap();
            for line in &new_lines {
                // Error banner detection
                if let Some(msg) = stats::detect_ollama_error(line) {
                    s.ollama_error_banner = Some(msg);
                }
                s.console.push_line(line.clone());
            }

            // Parse request records and write to SQLite.
            if let Some(ref db) = db {
                for line in &new_lines {
                    if let Some(rec) = stats::parse_log_line(line) {
                        let model_name = rec.model.clone();
                        if db.record(&rec).is_ok() {
                            if let Ok(st) = db.get_stats(&model_name) {
                                s.model_stats.insert(model_name, st);
                            }
                        }
                    }
                }
            }

            drop(s);
            ctx.request_repaint();
        }
    });
}

// ---------------------------------------------------------------------------
// Background status polling
// ---------------------------------------------------------------------------

fn start_status_polling(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        use sysinfo::{CpuRefreshKind, RefreshKind, System};
        let mut sys = System::new_with_specifics(
            RefreshKind::new().with_cpu(CpuRefreshKind::everything()),
        );
        loop {
            poll_once(&state, &ctx, &mut sys);
            thread::sleep(Duration::from_secs(4));
        }
    });
}

fn poll_once(state: &Arc<Mutex<GuiState>>, ctx: &egui::Context, sys: &mut sysinfo::System) {
    let (proxy_url, ollama_base) = {
        let s = state.lock().unwrap();
        (
            format!("http://{}:{}", s.proxy_host, s.proxy_port),
            s.models
                .first()
                .map(|m| m.ollama_base.clone())
                .unwrap_or_else(|| OLLAMA_DEFAULT_BASE.to_string()),
        )
    };

    let pid_alive = {
        use crate::config::pid_file_path;
        std::fs::read_to_string(pid_file_path())
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(process_alive)
            .unwrap_or(false)
    };
    let api_ok = health::check_once(&proxy_url).unwrap_or(false);
    let admin_ui_ok = if api_ok { health::check_admin_ui(&proxy_url) } else { false };

    let ollama_ok = ollama::is_online(&ollama_base);
    let local_models: Vec<ollama::LocalModel> = if ollama_ok {
        ollama::list_local_models(&ollama_base).unwrap_or_default()
    } else {
        vec![]
    };
    let loaded_models = if ollama_ok {
        ollama::list_loaded_models(&ollama_base).unwrap_or_default()
    } else {
        vec![]
    };

    let gpu_info = gpu::detect();

    // CPU usage via sysinfo (cross-platform: Linux, macOS, Windows).
    // refresh_cpu_usage() computes the delta since the last call; the first
    // call returns ~0 which is fine — subsequent polls (every 4 s) are accurate.
    sys.refresh_cpu_usage();
    let cpu_frac = sys.global_cpu_usage() / 100.0;

    let mut s = state.lock().unwrap();
    s.litellm_pid_alive = pid_alive;
    s.litellm_api_ok = api_ok;
    s.admin_ui_healthy = admin_ui_ok;
    s.ollama_online = ollama_ok;
    s.ollama_loaded = loaded_models;
    if gpu_info.is_some() {
        s.gpu_info = gpu_info;
    }
    s.cpu_usage = cpu_frac;

    // Models that have a digest but haven't had an update check started yet.
    let mut update_check_needed: Vec<(String, String, String)> = Vec::new();

    for m in s.models.iter_mut() {
        if matches!(m.status, ModelStatus::Pulling { .. } | ModelStatus::Deleting) {
            continue;
        }
        if ollama_ok {
            if let Some(local) = local_models.iter().find(|n| ollama::tag_matches(&n.name, &m.ollama_model)) {
                m.status = ModelStatus::Available;
                m.size_bytes = local.size_bytes;
                if m.digest != local.digest {
                    m.digest = local.digest.clone();
                    // Digest changed (fresh install or update) — re-check for updates.
                    m.update_check_started = false;
                    m.update_available = None;
                }
            } else {
                m.status = ModelStatus::NotFound;
                m.size_bytes = 0;
            }
        } else {
            m.status = ModelStatus::Unknown;
        }

        // Queue an update check for downloaded models that haven't been checked yet.
        if !m.update_check_started
            && !m.digest.is_empty()
            && !m.ollama_model.starts_with("hf.co/")
        {
            m.update_check_started = true;
            update_check_needed.push((
                m.name.clone(),
                m.ollama_model.clone(),
                m.digest.clone(),
            ));
        }
    }
    drop(s);

    // Spawn one lightweight thread per model that needs an update check.
    for (name, ollama_model, local_digest) in update_check_needed {
        let state2 = Arc::clone(state);
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let (family, tag) = match ollama_model.find(':') {
                Some(pos) => (ollama_model[..pos].to_string(), ollama_model[pos + 1..].to_string()),
                None => (ollama_model.clone(), "latest".to_string()),
            };
            let remote_digest = ollama::fetch_manifest_digest(&family, &tag);
            let update_available = remote_digest.map(|rd| rd != local_digest);
            let mut s2 = state2.lock().unwrap();
            if let Some(m) = s2.models.iter_mut().find(|m| m.name == name) {
                m.update_available = update_available;
            }
            drop(s2);
            ctx2.request_repaint();
        });
    }

    ctx.request_repaint();
}
