//! All `do_*` action methods — background-thread launchers for proxy lifecycle,
//! model downloads, size switches, and key rotation.

use crate::config::{config_path, AppConfig, BackendType, ModelConfig};
use crate::{ollama, process, setup};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::{
    background::{start_component_check, start_pull_thread}, LLMManagerApp, ModelStatus, ModelUiState, PullRequest, OLLAMA_DEFAULT_BASE,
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
            let cfg = AppConfig::load(&config_path()).unwrap_or(cfg_fallback);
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

    // ── Setup / repair ────────────────────────────────────────────────────────

    pub(super) fn do_setup(&self, ctx: egui::Context) {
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
            let result =
                setup::run_setup_logged(false, &stdin_slot, move |msg: String| {
                    state_log.lock().unwrap().console.push_line(msg);
                    ctx_log.request_repaint();
                });
            let mut s = state.lock().unwrap();
            s.setup_in_progress = false;
            s.setup_ready = setup::is_ready();
            if let Err(ref e) = result {
                tracing::error!("Setup failed: {e}");
                s.console.push_line(format!("✗ Setup failed: {e}"));
            } else {
                tracing::info!("Setup complete");
                s.console
                    .push_line("✓ Setup complete — you can now start LiteLLM.".to_string());
            }
            // Re-run component check so the repair banner updates
            drop(s);
            start_component_check(Arc::clone(&state), ctx.clone());
            ctx.request_repaint();
        });
    }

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
            let result =
                setup::repair_missing(&stdin_slot, move |msg: String| {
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
        let req = PullRequest { model_name, ollama_tag, ollama_base };
        let mut s = self.state.lock().unwrap();
        if s.active_pull_name.is_some() {
            s.pull_queue.push_back(req);
        } else {
            drop(s);
            start_pull_thread(Arc::clone(&self.state), ctx, req);
        }
    }

    pub(super) fn do_add_model(
        &mut self,
        ctx: egui::Context,
        model_name: String,
        tag: String,
    ) {
        let ollama_tag = format!("{}:{}", model_name, tag);
        if super::already_configured(&self.config, &ollama_tag) {
            return;
        }

        let base_name = if model_name.starts_with("hf.co/") {
            ollama::hf_short_name(model_name.trim_start_matches("hf.co/"))
        } else {
            model_name.clone()
        };
        let display_name =
            if !self.config.models.iter().any(|m| m.name == base_name) {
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
            ..Default::default()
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
                backend: BackendType::Ollama,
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

        self.do_pull_spec(
            ctx.clone(),
            display_name.clone(),
            ollama_tag,
            OLLAMA_DEFAULT_BASE.to_string(),
        );

        // Fetch tags for the new model in the background so size pills appear
        // after the download finishes without requiring a restart.
        {
            let state2 = Arc::clone(&self.state);
            let ctx2 = ctx.clone();
            let family = model_name.clone();
            let dname = display_name.clone();
            thread::spawn(move || {
                let tags = ollama::list_registry_tags(&family).unwrap_or_default();
                let description =
                    ollama::fetch_model_description(&family).unwrap_or_default();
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

        let is_loaded = self
            .state
            .lock()
            .unwrap()
            .ollama_loaded
            .iter()
            .any(|l| ollama::tag_matches(&l.name, &old_ollama_model));

        let ollama_base = self
            .state
            .lock()
            .unwrap()
            .models
            .iter()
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
            let result = ollama::pull_model(
                &ollama_base,
                &new_model,
                &cancel,
                move |frac, text: &str| {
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

    pub(super) fn do_regenerate_key(&mut self, ctx: egui::Context) {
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
        });
        if let Err(e) = self.config.save(&config_path()) {
            eprintln!("Failed to save config: {e}");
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
}
