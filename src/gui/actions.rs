//! All `do_*` action methods — background-thread launchers for proxy lifecycle,
//! model downloads, size switches, and key rotation.

use crate::config::{self, config_path, data_dir, AppConfig, BackendType, ModelConfig};
use crate::{database, health, ollama, process, setup};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::{
    background::{start_component_check, start_pull_thread, start_split_pull_thread},
    GuiState, LLMManagerApp, ModelStatus, ModelUiState, PgSetupState, PullRequest,
    SplitPullRequest, OLLAMA_DEFAULT_BASE,
};

impl LLMManagerApp {
    // ── Proxy lifecycle ────────────────────────────────────────────────────────

    pub(super) fn do_start(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        let cfg_fallback = self.config.clone();
        state.lock().unwrap().litellm_starting = true;
        ctx.request_repaint();
        thread::spawn(move || {
            tracing::info!("Starting LiteLLM proxy (GUI action)");
            let mut cfg = AppConfig::load(&config_path()).unwrap_or(cfg_fallback);

            // Assign ports to any new LlamaCpp models before starting servers.
            if config::allocate_llama_ports(&mut cfg) {
                let _ = cfg.save(&config_path());
            }

            // Start llama-server for each LlamaCpp model; health-gate before LiteLLM.
            start_llama_servers(&cfg, &state, &ctx);

            let result = process::start(&cfg, false);
            let mut s = state.lock().unwrap();
            s.litellm_starting = false;
            if let Err(ref e) = result {
                tracing::error!("LiteLLM start failed: {e}");
                s.console.push_line(format!("✗ Start error: {e}"));
            }
            drop(s);
            ctx.request_repaint();
        });
    }

    pub(super) fn do_stop(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);

        // Stop all llama-server instances before handing off to the background thread.
        stop_llama_servers(&state);

        state.lock().unwrap().litellm_stopping = true;
        ctx.request_repaint();
        thread::spawn(move || {
            tracing::info!("Stopping LiteLLM proxy (GUI action)");
            if let Err(e) = process::stop() {
                tracing::error!("LiteLLM stop failed: {e}");
            }
            state.lock().unwrap().litellm_stopping = false;
            ctx.request_repaint();
        });
    }

    /// Download and install the llama-server binary, streaming progress to the console.
    pub(super) fn do_install_llama_server(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.llama_installing = true;
            s.console.push_line("── Installing llama-server ──".to_string());
        }
        ctx.request_repaint();
        thread::spawn(move || {
            let log = {
                let state = Arc::clone(&state);
                let ctx = ctx.clone();
                move |msg: String| {
                    state.lock().unwrap().console.push_line(msg);
                    ctx.request_repaint();
                }
            };
            match setup::install_llama_server_logged(&log) {
                Ok(()) => log("✓ llama-server installed".to_string()),
                Err(e) => log(format!("✗ Install failed: {e}")),
            }
            state.lock().unwrap().llama_installing = false;
            start_component_check(Arc::clone(&state), ctx.clone());
            ctx.request_repaint();
        });
    }

    /// Download the staged update binary in the background.
    pub(super) fn do_download_update(&self, ctx: egui::Context) {
        let info = match self.state.lock().unwrap().update_info.clone() {
            Some(i) => i,
            None => return,
        };
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.update_downloading = true;
            s.update_error = None;
            s.console.push_line(format!("── Downloading update v{} ──", info.version));
        }
        ctx.request_repaint();
        thread::spawn(move || {
            let log = {
                let state = Arc::clone(&state);
                let ctx = ctx.clone();
                move |msg: String| {
                    state.lock().unwrap().console.push_line(msg);
                    ctx.request_repaint();
                }
            };
            match crate::updater::download_and_stage(&info, &log) {
                Ok(()) => {
                    let mut s = state.lock().unwrap();
                    s.update_staged = true;
                    s.update_downloading = false;
                }
                Err(e) => {
                    log(format!("✗ Download failed: {e}"));
                    let mut s = state.lock().unwrap();
                    s.update_downloading = false;
                    s.update_error = Some(e.to_string());
                }
            }
            ctx.request_repaint();
        });
    }

    /// Stop all managed sub-processes and apply the staged update.
    pub(super) fn do_apply_update(&self) {
        // Stop llama-servers so they don't get orphaned.
        stop_llama_servers(&self.state);
        // Attempt to stop LiteLLM gracefully (best-effort).
        let _ = crate::process::stop();
        // Apply — this either exec-replaces the process (Unix) or exits (Windows).
        if let Err(e) = crate::updater::restart_and_apply() {
            tracing::error!("Failed to apply update: {e}");
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("✗ Apply update failed: {e}"));
        }
    }

    pub(super) fn do_restart(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        let cfg_fallback = self.config.clone();
        state.lock().unwrap().litellm_stopping = true;
        ctx.request_repaint();
        thread::spawn(move || {
            tracing::info!("Restarting LiteLLM proxy (GUI action)");
            let cfg = AppConfig::load(&config_path()).unwrap_or(cfg_fallback);
            if let Err(e) = process::restart(&cfg) {
                tracing::error!("LiteLLM restart failed: {e}");
            }
            state.lock().unwrap().litellm_stopping = false;
            ctx.request_repaint();
        });
    }

    pub(super) fn do_open_admin_ui(&self, ctx: egui::Context, ui_url: String) {
        let state = Arc::clone(&self.state);
        let cfg_fallback = self.config.clone();
        {
            let mut s = state.lock().unwrap();
            s.litellm_starting = true;
            s.console
                .push_line("── Opening LiteLLM Admin UI ──".to_string());
        }
        ctx.request_repaint();

        thread::spawn(move || {
            let cfg_path = config_path();
            let cfg = AppConfig::load(&cfg_path).unwrap_or(cfg_fallback);

            // Start or restart LiteLLM as needed.
            // process::start handles ensure_database_ready internally.
            let running = state.lock().unwrap().litellm_pid_alive;
            if !running {
                state
                    .lock()
                    .unwrap()
                    .console
                    .push_line("Starting LiteLLM…".to_string());
                if let Err(e) = process::start(&cfg, false) {
                    state
                        .lock()
                        .unwrap()
                        .console
                        .push_line(format!("✗ Start failed: {e}"));
                    state.lock().unwrap().litellm_starting = false;
                    ctx.request_repaint();
                    return;
                }
            }

            let base_url = ui_url.trim_end_matches("/ui").to_string();
            match health::wait_until_ready(&base_url, 20, std::time::Duration::from_millis(500)) {
                Ok(true) => {}
                _ => state.lock().unwrap().console.push_line(
                    "LiteLLM started, but health check is still warming up.".to_string(),
                ),
            }

            if let Err(e) = open::that(&ui_url) {
                state
                    .lock()
                    .unwrap()
                    .console
                    .push_line(format!("✗ Could not open admin UI: {e}"));
            }

            state.lock().unwrap().litellm_starting = false;
            ctx.request_repaint();
        });
    }

    // ── Setup / repair ────────────────────────────────────────────────────────

    pub(super) fn do_repair(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        {
            let mut s = state.lock().unwrap();
            s.setup_in_progress = true;
            s.console
                .push_line("── Repairing missing components ──".to_string());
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
            if let Err(ref e) = result {
                tracing::error!("Repair failed: {e}");
                s.console.push_line(format!("✗ Repair failed: {e}"));
            } else {
                tracing::info!("Repair complete");
                s.console.push_line("✓ Repair complete.".to_string());
            }
            drop(s);
            start_component_check(Arc::clone(&state), ctx.clone());
            ctx.request_repaint();
        });
    }

    // ── Model operations ──────────────────────────────────────────────────────

    pub(super) fn do_delete(&self, ctx: egui::Context, model: &ModelUiState) {
        let state = Arc::clone(&self.state);
        let model_name = model.name.clone();
        let ollama_tag = model.ollama_model.clone();
        let ollama_base = model.ollama_base.clone();

        // Check if currently loaded in VRAM
        let is_loaded = self
            .state
            .lock()
            .unwrap()
            .ollama_loaded
            .iter()
            .any(|l| ollama::tag_matches(&l.name, &ollama_tag));

        {
            let mut s = state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == model_name) {
                m.status = ModelStatus::Deleting;
            }
        }
        ctx.request_repaint();

        thread::spawn(move || {
            tracing::info!("Deleting model '{}' ({})", model_name, ollama_tag);
            // Evict from GPU before deleting
            if is_loaded {
                let _ = ollama::unload_model(&ollama_base, &ollama_tag);
                thread::sleep(Duration::from_millis(800));
            }

            let result = ollama::delete_model(&ollama_base, &ollama_tag);
            let mut s = state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == model_name) {
                m.status = match result {
                    Ok(()) => {
                        tracing::info!("Deleted model '{}'", model_name);
                        ModelStatus::NotFound
                    }
                    Err(ref e) => {
                        tracing::error!("Delete '{}' failed: {e}", model_name);
                        ModelStatus::PullError(format!("Delete failed: {e}"))
                    }
                };
            }
            drop(s);
            ctx.request_repaint();
        });
    }

    pub(super) fn do_pull(&self, ctx: egui::Context, model: &ModelUiState) {
        self.do_pull_spec(
            ctx,
            model.name.clone(),
            model.ollama_model.clone(),
            model.ollama_base.clone(),
        );
    }

    pub(super) fn do_pull_spec(
        &self,
        ctx: egui::Context,
        model_name: String,
        ollama_tag: String,
        ollama_base: String,
    ) {
        let req = PullRequest {
            model_name,
            ollama_tag,
            ollama_base,
        };
        let mut s = self.state.lock().unwrap();
        if s.active_pull_name.is_some() {
            s.pull_queue.push_back(req);
        } else {
            drop(s);
            start_pull_thread(Arc::clone(&self.state), ctx, req);
        }
    }

    pub(super) fn do_add_model(&mut self, ctx: egui::Context, model_name: String, tag: String) {
        let ollama_tag = format!("{}:{}", model_name, tag);
        if super::already_configured(&self.config, &ollama_tag) {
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
            variant_tags: vec![tag.clone()],
            ..Default::default()
        });
        if let Err(e) = self.config.save(&config_path()) {
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("✗ Failed to save config: {e}"));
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
                backend: BackendType::Ollama,
                status: ModelStatus::Unknown,
                size_bytes: 0,
                digest: String::new(),
                update_available: None,
                update_check_started: false,
                available_tags: None,
                tags_loading: true,
            });
            s.console.push_line(format!(
                "Added {display_name} to configured models. Use its Download button to pull it."
            ));
        }
        ctx.request_repaint();

        // Fetch tags for the new model in the background so size pills appear
        // without requiring a restart.
        {
            let state2 = Arc::clone(&self.state);
            let ctx2 = ctx.clone();
            let family = model_name.clone();
            let dname = display_name.clone();
            thread::spawn(move || {
                let tags = ollama::list_registry_tags(&family).unwrap_or_default();
                let description = ollama::fetch_model_description(&family).unwrap_or_default();
                persist_variant_tags(&dname, &tags);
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

    pub(super) fn do_switch_size(
        &mut self,
        ctx: egui::Context,
        display_name: String,
        old_ollama_model: String,
        new_ollama_model: String,
    ) {
        if old_ollama_model == new_ollama_model {
            return;
        }

        // Update config
        if let Some(m) = self
            .config
            .models
            .iter_mut()
            .find(|m| m.name == display_name)
        {
            m.ollama_model = new_ollama_model.clone();
            m.size_hint = String::new();
            if let Some((_, tag)) = new_ollama_model.split_once(':') {
                if tag != "latest" && !m.variant_tags.iter().any(|t| t == tag) {
                    m.variant_tags.push(tag.to_string());
                }
            }
        }
        let _ = self.config.save(&config_path());

        // Update GuiState
        {
            let mut s = self.state.lock().unwrap();
            if let Some(m) = s.models.iter_mut().find(|m| m.name == display_name) {
                m.ollama_model = new_ollama_model.clone();
                m.size_hint = String::new();
                m.status = ModelStatus::Unknown;
                m.size_bytes = 0;
                m.digest = String::new();
                m.update_check_started = false;
                m.update_available = None;
            }
            s.console.push_line(format!(
                "Switched {display_name} from {old_ollama_model} to {new_ollama_model}."
            ));
        }
        ctx.request_repaint();

        if self.state.lock().unwrap().litellm_pid_alive {
            let cfg = self.config.clone();
            let state = Arc::clone(&self.state);
            let ctx2 = ctx.clone();
            let display = display_name.clone();
            let upstream = new_ollama_model.clone();
            thread::spawn(move || {
                match sync_litellm_model_alias(&cfg, &display, &upstream) {
                    Ok(()) => state.lock().unwrap().console.push_line(format!(
                        "Updated running LiteLLM route for {display} without restart."
                    )),
                    Err(e) => state.lock().unwrap().console.push_line(format!(
                        "! Could not update running LiteLLM route for {display}: {e}"
                    )),
                }
                ctx2.request_repaint();
            });
        }
    }

    pub(super) fn do_regenerate_key(&mut self, ctx: egui::Context) {
        self.config.server.api_key = crate::config::generate_api_key();
        self.key_revealed = false;
        if let Err(e) = self.config.save(&config_path()) {
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("✗ Failed to save config after key rotation: {e}"));
            return;
        }
        if self.state.lock().unwrap().litellm_pid_alive {
            self.do_restart(ctx);
        }
    }

    /// Add a non-Ollama backend model to the config and update the GUI state.
    /// No pull is initiated — the model is served by an external server.
    pub(super) fn do_add_backend_model(
        &mut self,
        ctx: egui::Context,
        display_name: String,
        model_name: String,
        api_base: String,
        backend: BackendType,
        api_key: Option<String>,
    ) {
        // Avoid duplicates
        if self.config.models.iter().any(|m| m.name == display_name) {
            return;
        }

        self.config.models.push(ModelConfig {
            name: display_name.clone(),
            ollama_model: model_name.clone(),
            ollama_base: api_base.clone(),
            description: String::new(),
            size_hint: String::new(),
            backend: backend.clone(),
            api_key: api_key.clone(),
            model_path: None,
            aliases: vec![],
            variant_tags: vec![],
            llama_server_port: None,
        });
        if let Err(e) = self.config.save(&config_path()) {
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("✗ Failed to save config: {e}"));
            return;
        }

        {
            let mut s = self.state.lock().unwrap();
            s.models.push(ModelUiState {
                name: display_name,
                ollama_model: model_name,
                description: String::new(),
                ollama_base: api_base,
                size_hint: String::new(),
                backend,
                // Non-Ollama: no pull needed — set Available immediately.
                status: ModelStatus::Available,
                size_bytes: 0,
                digest: String::new(),
                update_available: None,
                update_check_started: false,
                available_tags: Some(Vec::new()),
                tags_loading: false,
            });
        }

        // Restart LiteLLM so the new backend entry propagates to the YAML.
        let is_running = self.state.lock().unwrap().litellm_pid_alive;
        if is_running {
            self.do_restart(ctx);
        } else {
            ctx.request_repaint();
        }
    }

    // ── PostgreSQL setup ──────────────────────────────────────────────────────

    pub(super) fn do_setup_postgres(&self, ctx: egui::Context) {
        let state = Arc::clone(&self.state);
        let cfg_fallback = self.config.clone();

        state.lock().unwrap().pg_setup = PgSetupState::Working("Checking for PostgreSQL…".into());
        ctx.request_repaint();

        thread::spawn(move || {
            // Log callback: writes to both console and the status label.
            let state2 = Arc::clone(&state);
            let ctx2 = ctx.clone();
            let log = move |msg: String| {
                let mut s = state2.lock().unwrap();
                s.console.push_line(msg.clone());
                s.pg_setup = PgSetupState::Working(msg);
                drop(s);
                ctx2.request_repaint();
            };

            // Resolve a DATABASE_URL based on what we find.
            let url: Option<String> = match database::detect(&log) {
                database::Detection::LocalPostgresReachable => {
                    // Port 5432 is open. Use the already-configured URL if present,
                    // otherwise default to the embedded credentials.
                    let cfg_path = crate::config::config_path();
                    let existing = crate::config::AppConfig::load(&cfg_path)
                        .ok()
                        .and_then(|c| c.server.database_url);
                    if existing.is_some() {
                        log("Using existing DATABASE_URL.".into());
                        existing
                    } else {
                        log("PostgreSQL found — saving default connection URL.".into());
                        Some(database::embedded_db_url())
                    }
                }
                database::Detection::EmbeddedNotRunning => {
                    log("Starting embedded PostgreSQL…".into());
                    match database::start_embedded_postgres(&log) {
                        Ok(url) => Some(url),
                        Err(e) => {
                            state.lock().unwrap().pg_setup = PgSetupState::Failed(e.to_string());
                            ctx.request_repaint();
                            return;
                        }
                    }
                }
                database::Detection::LocalPostgresInstalledNotRunning => {
                    state.lock().unwrap().pg_setup = PgSetupState::PostgresFound;
                    state.lock().unwrap().console.push_line(
                        "PostgreSQL is installed but not running. \
                         Please start PostgreSQL, then click 'Set up PostgreSQL' again."
                            .into(),
                    );
                    ctx.request_repaint();
                    return;
                }
                database::Detection::Missing => {
                    log("PostgreSQL not found — downloading and installing embedded PostgreSQL (~350 MB)…".into());
                    match database::install_embedded_postgres(&log) {
                        Ok(url) => Some(url),
                        Err(e) => {
                            state.lock().unwrap().pg_setup = PgSetupState::Failed(e.to_string());
                            ctx.request_repaint();
                            return;
                        }
                    }
                }
            };

            // Save URL to config, then restart LiteLLM if it was running.
            if let Some(url) = url {
                let cfg_path = crate::config::config_path();
                let mut cfg = crate::config::AppConfig::load(&cfg_path).unwrap_or(cfg_fallback);
                cfg.server.database_url = Some(url.clone());
                match cfg.save(&cfg_path) {
                    Err(e) => {
                        state
                            .lock()
                            .unwrap()
                            .console
                            .push_line(format!("✗ Could not save config: {e}"));
                        state.lock().unwrap().pg_setup = PgSetupState::Failed(e.to_string());
                    }
                    Ok(()) => {
                        state.lock().unwrap().console.push_line(
                            "✓ DATABASE_URL saved. Start LiteLLM to apply the schema.".into(),
                        );
                        state.lock().unwrap().pg_setup =
                            PgSetupState::Ready("PostgreSQL is ready.".into());

                        let running = state.lock().unwrap().litellm_pid_alive;
                        if running {
                            state
                                .lock()
                                .unwrap()
                                .console
                                .push_line("Restarting LiteLLM with new database URL…".into());
                            ctx.request_repaint();
                            if let Ok(fresh) = crate::config::AppConfig::load(&cfg_path) {
                                if let Err(e) = process::restart(&fresh) {
                                    state
                                        .lock()
                                        .unwrap()
                                        .console
                                        .push_line(format!("✗ Restart failed: {e}"));
                                }
                            }
                        }
                    }
                }
            }

            ctx.request_repaint();
        });
    }

    pub(super) fn do_download_postgres(&self, ctx: egui::Context) {
        let url = database::postgresql_download_url();
        self.state
            .lock()
            .unwrap()
            .console
            .push_line(format!("Opening PostgreSQL download page: {url}"));
        if let Err(e) = open::that(url) {
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("Could not open PostgreSQL download page: {e}"));
        }
        ctx.request_repaint();
    }

    pub(super) fn do_unload(&self, ctx: egui::Context, ollama_model: String) {
        let ollama_base = self
            .state
            .lock()
            .unwrap()
            .models
            .iter()
            .find(|m| m.ollama_model == ollama_model)
            .map(|m| m.ollama_base.clone())
            .unwrap_or_else(|| OLLAMA_DEFAULT_BASE.to_string());

        thread::spawn(move || {
            let _ = ollama::unload_model(&ollama_base, &ollama_model);
            ctx.request_repaint();
        });
    }

    // ── Split GGUF download ────────────────────────────────────────────────────

    /// Add a llama.cpp ModelConfig entry and start downloading all shards.
    /// The model card appears immediately in the Configured panel with a
    /// Pulling progress bar; on completion the status flips to Available.
    pub(super) fn do_start_split_download(&mut self, ctx: egui::Context, req: SplitPullRequest) {
        // Deduplicate display name
        let short = ollama::hf_short_name(&req.model_id);
        let display_name = if !self.config.models.iter().any(|m| m.name == short) {
            short.clone()
        } else {
            format!("{}-{}", short, req.group.quant)
        };

        let target_dir = ollama::split_download_dir(&data_dir(), &req.model_id, &req.group.quant);
        let first_shard_path = req
            .group
            .parts
            .first()
            .map(|f| target_dir.join(&f.rfilename));

        let cfg = ModelConfig {
            name: display_name.clone(),
            ollama_model: format!("{}:{}", short, req.group.quant),
            ollama_base: "http://localhost:8080".to_string(),
            backend: BackendType::LlamaCpp,
            size_hint: format!("{:.1} GB", req.group.size_gb()),
            model_path: first_shard_path,
            ..Default::default()
        };

        self.config.models.push(cfg);
        if let Err(e) = self.config.save(&config_path()) {
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("✗ Failed to save config: {e}"));
            self.config.models.pop();
            return;
        }

        {
            let mut s = self.state.lock().unwrap();
            s.models.push(ModelUiState {
                name: display_name.clone(),
                ollama_model: format!("{}:{}", short, req.group.quant),
                ollama_base: "http://localhost:8080".to_string(),
                backend: BackendType::LlamaCpp,
                description: String::new(),
                size_hint: format!("{:.1} GB", req.group.size_gb()),
                status: ModelStatus::Unknown,
                size_bytes: 0,
                digest: String::new(),
                update_available: None,
                update_check_started: false,
                available_tags: None,
                tags_loading: false,
            });
        }

        start_split_pull_thread(Arc::clone(&self.state), ctx, display_name, req, target_dir);
    }
}

fn persist_variant_tags(model_name: &str, tags: &[String]) {
    if tags.is_empty() {
        return;
    }

    let path = config_path();
    let Ok(mut cfg) = AppConfig::load(&path) else {
        return;
    };
    let Some(model) = cfg.models.iter_mut().find(|m| m.name == model_name) else {
        return;
    };

    let mut changed = false;
    for tag in tags {
        if tag != "latest" && !model.variant_tags.iter().any(|t| t == tag) {
            model.variant_tags.push(tag.clone());
            changed = true;
        }
    }
    if changed {
        let _ = cfg.save(&path);
    }
}

fn sync_litellm_model_alias(
    cfg: &AppConfig,
    model_name: &str,
    upstream_model: &str,
) -> Result<(), String> {
    let model = cfg
        .models
        .iter()
        .find(|m| m.name == model_name)
        .ok_or_else(|| format!("model '{model_name}' not found in config"))?;

    let provider_model = match model.backend {
        BackendType::Ollama => format!("ollama/{upstream_model}"),
        BackendType::LlamaCpp | BackendType::OpenAiCompat | BackendType::VLlm => {
            format!("openai/{upstream_model}")
        }
    };
    let mut litellm_params = serde_json::json!({
        "model": provider_model,
        "api_base": model.ollama_base,
    });
    if let Some(key) = &model.api_key {
        litellm_params["api_key"] = serde_json::Value::String(key.clone());
    }

    let payload = serde_json::json!({
        "model_name": model_name,
        "litellm_params": litellm_params,
    });
    let base_url = format!("http://{}:{}", cfg.server.host, cfg.server.port);
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .map_err(|e| e.to_string())?;

    post_litellm_model_management(
        &client,
        &base_url,
        &cfg.server.api_key,
        "/model/update",
        &payload,
    )
    .or_else(|_| {
        post_litellm_model_management(
            &client,
            &base_url,
            &cfg.server.api_key,
            "/model/new",
            &payload,
        )
    })
}

fn post_litellm_model_management(
    client: &reqwest::blocking::Client,
    base_url: &str,
    api_key: &str,
    path: &str,
    payload: &serde_json::Value,
) -> Result<(), String> {
    let resp = client
        .post(format!("{base_url}{path}"))
        .bearer_auth(api_key)
        .json(payload)
        .send()
        .map_err(|e| e.to_string())?;
    let status = resp.status();
    if status.is_success() {
        Ok(())
    } else {
        let body = resp.text().unwrap_or_default();
        Err(format!("{path} returned {status}: {body}"))
    }
}

// ---------------------------------------------------------------------------
// llama-server lifecycle helpers (free functions — called from do_start/do_stop)
// ---------------------------------------------------------------------------

/// Spawn a llama-server instance for every `LlamaCpp` model in `cfg` that has
/// both a `model_path` and a `llama_server_port`.  After spawning all of them,
/// waits up to 30 s per-model for `/health` to return 200 before continuing.
/// Runs synchronously on the `do_start` background thread.
fn start_llama_servers(
    cfg: &AppConfig,
    state: &Arc<std::sync::Mutex<GuiState>>,
    ctx: &egui::Context,
) {
    use crate::config::exe;
    use std::process::Stdio;

    let llama_bin = {
        let bundled = data_dir().join("bin").join(exe("llama-server"));
        if bundled.exists() {
            bundled
        } else {
            std::path::PathBuf::from(exe("llama-server"))
        }
    };

    let push = |msg: String| {
        state.lock().unwrap().console.push_line(msg);
        ctx.request_repaint();
    };

    for model in &cfg.models {
        if model.backend != BackendType::LlamaCpp {
            continue;
        }
        let model_path = match &model.model_path {
            Some(p) => p.clone(),
            None => {
                push(format!(
                    "⚠ {} has no model_path — skipping llama-server start",
                    model.name
                ));
                continue;
            }
        };
        let port = match model.llama_server_port {
            Some(p) => p,
            None => {
                push(format!(
                    "⚠ {} has no port — skipping llama-server start",
                    model.name
                ));
                continue;
            }
        };

        // Skip if already tracked
        if state.lock().unwrap().llama_pids.contains_key(&model.name) {
            continue;
        }

        push(format!(
            "Starting llama-server for {} on port {port}…",
            model.name
        ));

        let mut cmd = std::process::Command::new(&llama_bin);
        cmd.args([
            "--model",
            model_path.to_str().unwrap_or(""),
            "--port",
            &port.to_string(),
            "--host",
            "127.0.0.1",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }

        match cmd.spawn() {
            Ok(child) => {
                let pid = child.id();
                // Detach the child — we track it by PID and wait in a cleanup thread.
                let state_clone = Arc::clone(state);
                let model_name_clone = model.name.clone();
                let ctx_clone = ctx.clone();
                thread::spawn(move || {
                    // Wait for natural exit so the OS can reap the process.
                    drop(child.wait_with_output());
                    state_clone
                        .lock()
                        .unwrap()
                        .llama_pids
                        .remove(&model_name_clone);
                    ctx_clone.request_repaint();
                });

                state.lock().unwrap().llama_pids.insert(model.name.clone(), pid);
                push(format!("  llama-server PID {pid} (port {port})"));

                // Health-gate: poll /health for up to 30 s.
                let health_url = format!("http://127.0.0.1:{port}/health");
                let client = reqwest::blocking::Client::builder()
                    .timeout(Duration::from_secs(2))
                    .build()
                    .unwrap_or_default();
                let deadline =
                    std::time::Instant::now() + Duration::from_secs(30);
                loop {
                    if std::time::Instant::now() >= deadline {
                        push(format!(
                            "  ⚠ llama-server on port {port} did not become healthy within 30 s"
                        ));
                        break;
                    }
                    if client
                        .get(&health_url)
                        .send()
                        .is_ok_and(|r| r.status().is_success())
                    {
                        push(format!("  ✓ llama-server ready on port {port}"));
                        break;
                    }
                    thread::sleep(Duration::from_millis(500));
                }
            }
            Err(e) => {
                push(format!(
                    "  ✗ Failed to start llama-server for {}: {e}",
                    model.name
                ));
            }
        }
    }
}

/// Send SIGTERM / `taskkill /F` to every tracked llama-server PID and clear
/// the pid map.  Called synchronously from `do_stop` before the LiteLLM
/// stop thread is spawned.
fn stop_llama_servers(state: &Arc<std::sync::Mutex<GuiState>>) {
    let pids: Vec<(String, u32)> = state
        .lock()
        .unwrap()
        .llama_pids
        .iter()
        .map(|(k, v)| (k.clone(), *v))
        .collect();

    for (name, pid) in pids {
        tracing::info!("Stopping llama-server for {name} (PID {pid})");
        if let Err(e) = process::kill_by_pid(pid) {
            tracing::warn!("Failed to stop llama-server for {name}: {e}");
        }
        state.lock().unwrap().llama_pids.remove(&name);
    }
}
