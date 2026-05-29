//! Model cards, search, popular, and HuggingFace hub sections.

use crate::{gpu, ollama};
use egui::{Align, Color32, Layout, RichText};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;

use super::{
    background::{fetch_hf_files_parallel, fetch_tags_parallel, FetchTarget, HfFetchTarget},
    HfResultEntry, LLMManagerApp, ModelStatus, ModelUiState, SearchResultEntry,
};

impl LLMManagerApp {
    pub(super) fn draw_models_section(&self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (ollama_online, models, ollama_loaded, gpu_info) = {
            let s = self.state.lock().unwrap();
            (
                s.ollama_online,
                s.models.clone(),
                s.ollama_loaded.clone(),
                s.gpu_info.clone(),
            )
        };

        let models_dir = ollama::models_dir();
        ui.horizontal(|ui| {
            let store_font_size = 13.5;
            ui.label(RichText::new("Stored in:").weak().size(store_font_size));
            ui.label(
                RichText::new(models_dir.display().to_string())
                    .monospace()
                    .size(store_font_size)
                    .weak(),
            );
            if ui.button(RichText::new("Open folder")).clicked() {
                let _ = open::that(&models_dir);
            }
        });
        ui.add_space(4.0);

        let available_models: Vec<&ModelUiState> = models
            .iter()
            .filter(|m| matches!(m.status, ModelStatus::Available))
            .collect();
        let configured_models: Vec<&ModelUiState> = models
            .iter()
            .filter(|m| !matches!(m.status, ModelStatus::Available))
            .collect();

        egui::CollapsingHeader::new(RichText::new("Available Models").size(16.0).strong())
            .default_open(!available_models.is_empty())
            .show(ui, |ui| {
                ui.add_space(4.0);

                if available_models.is_empty() {
                    ui.label(
                        RichText::new("No downloaded models available.")
                            .small()
                            .weak(),
                    );
                } else {
                    for model in available_models {
                        let loaded_vram_mb = ollama_loaded
                            .iter()
                            .find(|l| ollama::tag_matches(&l.name, &model.ollama_model))
                            .map(|l| l.size_vram_mb);
                        self.draw_model_card(
                            ui,
                            ctx,
                            model,
                            ollama_online,
                            &gpu_info,
                            loaded_vram_mb,
                        );
                        ui.add_space(6.0);
                    }
                }
            });
        ui.add_space(4.0);

        egui::CollapsingHeader::new(RichText::new("Ollama Models").size(16.0).strong())
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);

                egui::CollapsingHeader::new(
                    RichText::new("Pre-Configured").strong().small(),
                )
                .default_open(false)
                .show(ui, |ui| {
                    ui.add_space(4.0);

                    if configured_models.is_empty() {
                        ui.colored_label(
                            Color32::GRAY,
                            if models.is_empty() {
                                "No models configured — run `llm-manager config init` to populate defaults."
                            } else {
                                "All configured models are downloaded."
                            },
                        );
                    } else {
                        for model in &configured_models {
                            let loaded_vram_mb = if matches!(model.status, ModelStatus::Deleting) {
                                // Deleting — suppress the "In VRAM" badge so it doesn't flash during eviction.
                                None
                            } else {
                                ollama_loaded
                                    .iter()
                                    .find(|l| ollama::tag_matches(&l.name, &model.ollama_model))
                                    .map(|l| l.size_vram_mb)
                            };
                            self.draw_model_card(
                                ui,
                                ctx,
                                model,
                                ollama_online,
                                &gpu_info,
                                loaded_vram_mb,
                            );
                            ui.add_space(6.0);
                        }
                    }
                });

                ui.add_space(4.0);

                egui::CollapsingHeader::new(RichText::new("Popular Models").strong().small())
                    .default_open(false)
                    .show(ui, |ui| {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(if gpu_info.is_some() {
                                "Popular models that fit your GPU"
                            } else {
                                "Popular models"
                            })
                            .small()
                            .weak(),
                        );
                        ui.add_space(4.0);
                        self.draw_popular_section(ui, &gpu_info);
                    });
            });

        self.draw_hf_section(ui, &gpu_info);
        ui.add_space(8.0);

        self.draw_search_section(ui, ctx, &gpu_info);
    }

    /// Flat model browser for the right-side panel.
    /// Order: installed → preconfigured → popular Ollama → HuggingFace → search.
    pub(super) fn draw_models_panel(&self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (ollama_online, models, ollama_loaded, gpu_info) = {
            let s = self.state.lock().unwrap();
            (
                s.ollama_online,
                s.models.clone(),
                s.ollama_loaded.clone(),
                s.gpu_info.clone(),
            )
        };

        let installed: Vec<&ModelUiState> = models
            .iter()
            .filter(|m| matches!(m.status, ModelStatus::Available))
            .collect();
        let configured: Vec<&ModelUiState> = models
            .iter()
            .filter(|m| !matches!(m.status, ModelStatus::Available))
            .collect();

        // ── Section: Installed ────────────────────────────────────────────────
        section_label(ui, "Installed");
        if installed.is_empty() {
            ui.label(RichText::new("No downloaded models.").small().weak());
        } else {
            for model in &installed {
                let loaded_vram_mb = ollama_loaded
                    .iter()
                    .find(|l| ollama::tag_matches(&l.name, &model.ollama_model))
                    .map(|l| l.size_vram_mb);
                self.draw_model_card(ui, ctx, model, ollama_online, &gpu_info, loaded_vram_mb);
                ui.add_space(6.0);
            }
        }

        ui.add_space(4.0);

        // ── Section: Configured (not yet installed) ───────────────────────────
        section_label(ui, "Configured");
        if configured.is_empty() {
            ui.label(
                RichText::new(if models.is_empty() {
                    "No models configured."
                } else {
                    "All configured models are installed."
                })
                .small()
                .weak(),
            );
        } else {
            for model in &configured {
                let loaded_vram_mb = if matches!(model.status, ModelStatus::Deleting) {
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

        // ── Section: Popular Ollama ───────────────────────────────────────────
        section_label(ui, "Popular on Ollama");
        self.draw_popular_section(ui, &gpu_info);

        ui.add_space(4.0);

        // ── Section: HuggingFace GGUF ─────────────────────────────────────────
        section_label(ui, "HuggingFace GGUF");
        self.draw_hf_flat(ui, &gpu_info);

        ui.add_space(4.0);

        // ── Section: Search ───────────────────────────────────────────────────
        section_label(ui, "Search");
        self.draw_search_section(ui, ctx, &gpu_info);
    }

    fn draw_search_section(
        &self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        gpu_info: &Option<gpu::GpuInfo>,
    ) {
        let (ollama_busy, ollama_error, ollama_results, hf_busy, hf_error, hf_results) = {
            let s = self.state.lock().unwrap();
            (
                s.search_busy,
                s.search_error.clone(),
                s.search_results.clone(),
                s.hf_search_busy,
                s.hf_search_error.clone(),
                s.hf_search_results.clone(),
            )
        };

        egui::CollapsingHeader::new(RichText::new("Search for Models").size(16.0).strong())
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);

                {
                    let mut s = self.state.lock().unwrap();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Ollama Registry").weak());
                        let te = ui.add(
                            egui::TextEdit::singleline(&mut s.search_query_buf)
                                .hint_text("e.g. llama3, qwen, mistral…")
                                .desired_width(240.0),
                        );
                        let enter =
                            te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let clicked = ui
                            .add_enabled(
                                !ollama_busy && !s.search_query_buf.is_empty(),
                                egui::Button::new("Search"),
                            )
                            .clicked();
                        if (enter || clicked) && !s.search_query_buf.is_empty() {
                            s.search_trigger = true;
                        }
                        if ollama_busy {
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

                ui.add_space(4.0);

                {
                    let mut s = self.state.lock().unwrap();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("HuggingFace GGUF").weak());
                        let te = ui.add(
                            egui::TextEdit::singleline(&mut s.hf_search_query)
                                .hint_text("e.g. llama, qwen, mistral…")
                                .desired_width(240.0),
                        );
                        let enter =
                            te.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let clicked = ui
                            .add_enabled(
                                !hf_busy && !s.hf_search_query.is_empty(),
                                egui::Button::new("Search HF"),
                            )
                            .clicked();
                        if (enter || clicked) && !s.hf_search_query.is_empty() {
                            s.hf_search_trigger = true;
                        }
                        if hf_busy {
                            ui.add(egui::Spinner::new());
                        }
                    });
                }

                let hf_trigger = {
                    let mut s = self.state.lock().unwrap();
                    let t = s.hf_search_trigger;
                    s.hf_search_trigger = false;
                    t
                };
                if hf_trigger {
                    let q = self.state.lock().unwrap().hf_search_query.clone();
                    self.do_hf_search_bg(ctx.clone(), q);
                }

                if let Some(err) = &ollama_error {
                    ui.colored_label(Color32::LIGHT_RED, format!("Ollama search failed: {err}"));
                }
                if let Some(err) = &hf_error {
                    ui.colored_label(
                        Color32::LIGHT_RED,
                        format!("HuggingFace search failed: {err}"),
                    );
                }

                ui.add_space(4.0);
                for entry in &ollama_results {
                    self.draw_registry_card(ui, entry, gpu_info, false);
                    ui.add_space(4.0);
                }
                for entry in &hf_results {
                    self.draw_hf_card(ui, entry, gpu_info);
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
                if self
                    .config
                    .models
                    .iter()
                    .any(|m| m.ollama_model.split(':').next() == Some(e.model.name.as_str()))
                {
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

        if fitting.is_empty() && !popular_loaded {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(RichText::new("Loading popular models…").small().weak());
            });
            return;
        }

        if fitting.is_empty() {
            ui.label(RichText::new("No popular models to show.").small().weak());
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

        // Compute the default add target (largest GPU-fitting; fallback: smallest).
        let default_add_target: Option<(String, bool)> = entry.tags.as_ref().and_then(|tags| {
            // Largest tag whose VRAM estimate fits
            let best_gpu = tags
                .iter()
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

            // ── Row 1: name  |  [right] size estimate + Add button ────────
            ui.horizontal(|ui| {
                ui.label(RichText::new(&entry.model.name).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match &default_add_target {
                        Some((tag, is_cpu_only)) => {
                            let full_tag = format!("{}:{}", entry.model.name, tag);
                            let already_added = super::already_configured(&self.config, &full_tag);
                            let btn_label = if already_added {
                                "✓ Added"
                            } else if *is_cpu_only {
                                "Add (CPU)"
                            } else {
                                "Add"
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
                                if ui.button("Add").clicked() {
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
                                let already_added = super::already_configured(&self.config, &full_tag);
                                if already_added {
                                    let resp = super::pill(ui, tag, false);
                                    resp.on_hover_text("Already in your configured models");
                                } else {
                                    let (resp, clicked) = super::pill_button(ui, tag, too_large);
                                    if too_large {
                                        resp.on_hover_text(
                                            "Too large for GPU — add anyway, then download from the model card",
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

    pub(super) fn draw_model_card(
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

        ui.push_id(&model.name, |ui| {
            ui.group(|ui| {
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
                                if model.backend.is_ollama() {
                                    // Ollama-specific actions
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
                                        && ui
                                            .small_button("↑ Update")
                                            .on_hover_text(
                                                "A newer version is available in the registry",
                                            )
                                            .clicked()
                                    {
                                        self.do_pull(ctx.clone(), model);
                                    }
                                } else {
                                    // Non-Ollama backend: show backend type + server URL
                                    let health_ok = self
                                        .state
                                        .lock()
                                        .unwrap()
                                        .backend_health
                                        .get(&model.ollama_base)
                                        .map(|h| h.online)
                                        .unwrap_or(false);
                                    if health_ok {
                                        super::led(ui, Color32::GREEN);
                                    } else {
                                        super::led_off(ui, Color32::LIGHT_RED);
                                    }
                                    ui.label(
                                        RichText::new(model.backend.label())
                                            .small()
                                            .color(Color32::from_rgb(140, 140, 160)),
                                    );
                                }

                                // Remove button (available for all backend types)
                                if ui.small_button("Remove").clicked() {
                                    self.state.lock().unwrap().pending_remove =
                                        Some(model.name.clone());
                                }
                                ui.label(RichText::new("Available").small().color(Color32::GREEN));
                                if model.backend.is_ollama() {
                                    super::led(ui, Color32::GREEN);
                                }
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
                                        ui.label(
                                            RichText::new("Queued")
                                                .small()
                                                .color(Color32::LIGHT_BLUE),
                                        );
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
                                super::led_off(ui, Color32::GRAY);
                            }
                            ModelStatus::Pulling { fraction, text } => {
                                let frac = *fraction;
                                let pct = if frac > 0.0 {
                                    format!("{:.0}%", frac * 100.0)
                                } else {
                                    text.clone()
                                };
                                // Cancel button for the active pull
                                let is_active =
                                    self.state.lock().unwrap().active_pull_name.as_deref()
                                        == Some(&model.name);
                                if is_active && ui.small_button("Cancel").clicked() {
                                    if let Some(cancel) =
                                        self.state.lock().unwrap().active_cancel.clone()
                                    {
                                        cancel.store(true, Ordering::Relaxed);
                                    }
                                }
                                ui.add(egui::ProgressBar::new(frac).desired_width(160.0).text(pct));
                                ui.label(
                                    RichText::new("Downloading")
                                        .small()
                                        .color(Color32::LIGHT_BLUE),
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

                // ── Row 2: description + source ───────────────────────────────
                let source_label = model_source_label(model);
                if !model.description.is_empty() || !source_label.is_empty() {
                    ui.add_space(2.0);
                    let half_w = (ui.available_width() * 0.6).max(220.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(half_w, f32::INFINITY),
                        egui::Layout::top_down(Align::LEFT),
                        |ui| {
                            if !model.description.is_empty() {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&model.description)
                                            .size(12.0)
                                            .color(Color32::from_rgb(195, 195, 205)),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.label(
                                RichText::new(format!("(model source: {source_label})"))
                                    .size(11.0)
                                    .weak(),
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
                                        let vram_gb = super::parse_size_hint_gb(&model.size_hint)
                                            .or_else(|| ollama::estimate_vram_gb(current_tag));
                                        let too_large = gpu_info.as_ref().is_some_and(|g| {
                                            vram_gb.is_some_and(|v| g.too_large(v))
                                        });
                                        let is_downloaded =
                                            matches!(model.status, ModelStatus::Available);
                                        let resp = if is_downloaded {
                                            super::pill_selected(ui, current_tag, too_large)
                                        } else {
                                            super::pill(ui, current_tag, too_large)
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
                                                super::pill_selected(ui, tag, too_large)
                                            } else {
                                                super::pill(ui, tag, too_large)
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
                                            let (resp, clicked) =
                                                super::pill_button(ui, tag, too_large);
                                            if too_large {
                                                resp.on_hover_text(format!(
                                                "~{:.1} GB — too large for GPU, will run on CPU. \
                                                 Click to select, then use Download.",
                                                vram_gb.unwrap_or(0.0)
                                            ));
                                            } else if let Some(gb) = vram_gb {
                                                resp.on_hover_text(format!(
                                                "~{gb:.1} GB VRAM — click to select this size, then use Download"
                                            ));
                                            } else {
                                                resp.on_hover_text(
                                                    "Click to select this size, then use Download",
                                                );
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
                                        let vram_gb = super::parse_size_hint_gb(&model.size_hint)
                                            .or_else(|| ollama::estimate_vram_gb(current_tag));
                                        let too_large = gpu_info.as_ref().is_some_and(|g| {
                                            vram_gb.is_some_and(|v| g.too_large(v))
                                        });
                                        let is_downloaded =
                                            matches!(model.status, ModelStatus::Available);
                                        let resp = if is_downloaded {
                                            super::pill_selected(ui, current_tag, too_large)
                                        } else {
                                            super::pill(ui, current_tag, too_large)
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
                    ui.add(egui::ProgressBar::new(*fraction).desired_width(ui.available_width()));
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
                                    super::format_tokens(st.tokens_in),
                                    super::format_tokens(st.tokens_out),
                                    st.latency_p50_ms / 1000.0,
                                    st.latency_p95_ms / 1000.0,
                                ))
                                .small()
                                .weak(),
                            );
                            if !st.recent_latencies.is_empty() {
                                super::draw_sparkline(ui, &st.recent_latencies, 80.0, 16.0);
                            }
                        });
                    }
                }
            });
        }); // group + push_id
    }

    /// HuggingFace popular GGUF section without a collapsing header wrapper.
    fn draw_hf_flat(&self, ui: &mut egui::Ui, gpu_info: &Option<gpu::GpuInfo>) {
        let gpu_total_mb = gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(u64::MAX);
        let (popular, popular_loaded) = {
            let s = self.state.lock().unwrap();
            (s.hf_popular.clone(), s.hf_popular_loaded)
        };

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
                    Some(_) => false,
                    None => true,
                }
            })
            .take(8)
            .collect();

        if fitting.is_empty() {
            ui.label(RichText::new("No GGUF models fit your GPU.").small().weak());
            return;
        }

        for entry in fitting {
            self.draw_hf_card(ui, entry, gpu_info);
            ui.add_space(4.0);
        }
    }

    fn draw_hf_section(&self, ui: &mut egui::Ui, gpu_info: &Option<gpu::GpuInfo>) {
        let gpu_total_mb = gpu_info.as_ref().map(|g| g.total_mb).unwrap_or(u64::MAX);

        let (popular, popular_loaded) = {
            let s = self.state.lock().unwrap();
            (s.hf_popular.clone(), s.hf_popular_loaded)
        };

        egui::CollapsingHeader::new(RichText::new("HuggingFace Hub (GGUF)").size(16.0).strong())
            .default_open(false)
            .show(ui, |ui| {
                ui.add_space(4.0);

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
                        if self
                            .config
                            .models
                            .iter()
                            .any(|m| m.ollama_model.starts_with(&prefix))
                        {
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

        // Best add target: largest GPU-fitting file; fallback smallest (CPU).
        let default_add_target: Option<(String, f32, bool)> =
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

        let any_configured = self
            .config
            .models
            .iter()
            .any(|m| m.ollama_model.starts_with(&hf_prefix));

        ui.push_id(&entry.model.model_id, |ui| {
            ui.group(|ui| {
                ui.set_width(ui.available_width());

                // ── Row 1: name | size + Add button ─────────────────────────
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&short_name).strong());
                    ui.label(
                        RichText::new(format!("by {username}"))
                            .small()
                            .weak(),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match &default_add_target {
                            Some((quant, size_gb, is_cpu_only)) => {
                                let btn = if any_configured {
                                    "✓ Added"
                                } else if *is_cpu_only {
                                    "Add (CPU)"
                                } else {
                                    "Add"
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
                                let added = super::already_configured(&self.config, &ollama_tag);
                                if added {
                                    super::pill(ui, &quant, false)
                                        .on_hover_text("Already in your configured models");
                                } else {
                                    let (resp, clicked) = super::pill_button(ui, &quant, too_large);
                                    if too_large {
                                        resp.on_hover_text(format!(
                                            "~{:.1} GB — too large for GPU. Add anyway, then download from the model card.",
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
        thread::spawn(move || match ollama::search_hf_gguf(&query) {
            Ok(models) => {
                let entries: Vec<HfResultEntry> = models
                    .into_iter()
                    .take(8)
                    .map(|m| HfResultEntry {
                        model: m,
                        files: None,
                        files_loading: true,
                    })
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

        thread::spawn(move || match ollama::search_registry(&query) {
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
        });
    }
}

/// Draw a labelled horizontal rule that separates sections in the models panel.
fn section_label(ui: &mut egui::Ui, title: &str) {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(title)
                .small()
                .strong()
                .color(egui::Color32::from_gray(160)),
        );
        let rect = ui.available_rect_before_wrap();
        let y = rect.center().y;
        ui.painter().hline(
            rect.x_range(),
            y,
            egui::Stroke::new(1.0, egui::Color32::from_gray(60)),
        );
    });
    ui.add_space(6.0);
}

fn model_source_label(model: &ModelUiState) -> String {
    if !model.backend.is_ollama() {
        return model.backend.label().to_string();
    }

    if model.ollama_model.starts_with("hf.co/") {
        "HuggingFace Hub".to_string()
    } else {
        "Ollama Registry".to_string()
    }
}
