//! "Backend Servers" section — health indicators for non-Ollama backends,
//! the "Add Backend Model" form, and the LM Studio one-click import panel.

use crate::backends;
use crate::config::BackendType;
use egui::{Align, Color32, Layout, RichText};

use super::LLMManagerApp;

impl LLMManagerApp {
    pub(super) fn draw_backends_section(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // ── Backend health indicators (non-Ollama only) ────────────────────
        {
            let s = self.state.lock().unwrap();
            let non_ollama_models: Vec<_> = s
                .models
                .iter()
                .filter(|m| !m.backend.is_ollama())
                .collect::<Vec<_>>();

            if !non_ollama_models.is_empty() {
                ui.label(RichText::new("Backend Servers").size(16.0).strong());
                ui.add_space(4.0);

                // Deduplicate by base URL
                let mut seen: std::collections::HashSet<String> =
                    std::collections::HashSet::new();
                for m in &non_ollama_models {
                    if seen.insert(m.ollama_base.clone()) {
                        let health = s.backend_health.get(&m.ollama_base);
                        let online = health.map(|h| h.online).unwrap_or(false);
                        let checked = health.is_some();

                        ui.horizontal(|ui| {
                            if checked {
                                if online {
                                    super::led(ui, Color32::GREEN);
                                    ui.label(RichText::new("Online").small().color(Color32::GREEN));
                                } else {
                                    super::led_off(ui, Color32::LIGHT_RED);
                                    ui.label(
                                        RichText::new("Offline")
                                            .small()
                                            .color(Color32::LIGHT_RED),
                                    );
                                }
                            } else {
                                ui.add(egui::Spinner::new().size(12.0));
                                ui.label(RichText::new("Checking…").small().weak());
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{}  ({})",
                                    m.ollama_base,
                                    m.backend.label()
                                ))
                                .monospace()
                                .small()
                                .weak(),
                            );
                        });
                        ui.add_space(2.0);
                    }
                }
                ui.add_space(6.0);
                ui.separator();
                ui.add_space(6.0);
            }
        }

        egui::CollapsingHeader::new(
            RichText::new("Add Backend Model").size(16.0).strong(),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.add_space(4.0);
            self.draw_add_backend_form(ui, ctx);
            ui.add_space(10.0);
            self.draw_lmstudio_import(ui, ctx);
        });
    }

    // ── "Add Backend Model" form ──────────────────────────────────────────

    fn draw_add_backend_form(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.label(RichText::new("Manual Backend Model").strong().small());
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Configure a model served by llama.cpp, vLLM, LM Studio, or any \
                 OpenAI-compatible server.",
            )
            .small()
            .weak(),
        );
        ui.add_space(6.0);

        // ── Backend type selector ─────────────────────────────────────────
        ui.horizontal(|ui| {
            ui.label("Backend:");
            for backend in BackendType::all() {
                let selected = &self.add_backend_type == backend;
                if ui
                    .selectable_label(selected, backend.label())
                    .clicked()
                    && !selected
                {
                    self.add_backend_type = backend.clone();
                    // Pre-fill the URL with the default for this backend type.
                    if self.add_backend_url.is_empty()
                        || BackendType::all()
                            .iter()
                            .any(|b| b.default_base() == self.add_backend_url)
                    {
                        self.add_backend_url = backend.default_base();
                    }
                }
            }
        });
        ui.add_space(4.0);

        // ── Display name ──────────────────────────────────────────────────
        ui.horizontal(|ui| {
            ui.label("Display name:");
            ui.add(
                egui::TextEdit::singleline(&mut self.add_backend_name)
                    .hint_text("e.g. llama3-local")
                    .desired_width(200.0),
            );
        });
        ui.add_space(2.0);

        // ── Model name on server ──────────────────────────────────────────
        ui.horizontal(|ui| {
            ui.label("Model name:");
            ui.add(
                egui::TextEdit::singleline(&mut self.add_backend_model)
                    .hint_text("name the server uses (e.g. llama3-8b-instruct)")
                    .desired_width(240.0)
                    .font(egui::TextStyle::Monospace),
            );
        });
        ui.add_space(2.0);

        // ── Server URL ────────────────────────────────────────────────────
        ui.horizontal(|ui| {
            ui.label("Server URL:");
            ui.add(
                egui::TextEdit::singleline(&mut self.add_backend_url)
                    .hint_text(self.add_backend_type.default_base())
                    .desired_width(280.0)
                    .font(egui::TextStyle::Monospace),
            );
        });
        ui.add_space(2.0);

        // ── Optional API key (hidden for Ollama) ──────────────────────────
        if !self.add_backend_type.is_ollama() {
            ui.horizontal(|ui| {
                ui.label("API key:");
                ui.add(
                    egui::TextEdit::singleline(&mut self.add_backend_key)
                        .hint_text("optional — leave blank if not required")
                        .desired_width(240.0)
                        .password(true)
                        .font(egui::TextStyle::Monospace),
                );
            });
            ui.add_space(2.0);
        }

        ui.add_space(4.0);

        let can_add = !self.add_backend_name.trim().is_empty()
            && !self.add_backend_model.trim().is_empty()
            && !self.add_backend_url.trim().is_empty();

        if ui
            .add_enabled(can_add, egui::Button::new("Add Model"))
            .clicked()
        {
            let name = self.add_backend_name.trim().to_string();
            let model = self.add_backend_model.trim().to_string();
            let url = self.add_backend_url.trim().to_string();
            let key = if self.add_backend_key.trim().is_empty() {
                None
            } else {
                Some(self.add_backend_key.trim().to_string())
            };
            let backend = self.add_backend_type.clone();

            if self.config.models.iter().any(|m| m.name == name) {
                self.add_backend_error =
                    Some(format!("A model named '{name}' already exists."));
            } else {
                self.do_add_backend_model(ctx.clone(), name, model, url, backend, key);
                self.add_backend_name.clear();
                self.add_backend_model.clear();
                self.add_backend_key.clear();
                self.add_backend_error = None;
            }
        }

        if let Some(err) = &self.add_backend_error {
            ui.add_space(4.0);
            ui.colored_label(Color32::LIGHT_RED, err);
        }
    }

    // ── LM Studio import panel ────────────────────────────────────────────

    fn draw_lmstudio_import(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.separator();
        ui.add_space(4.0);
        ui.label(RichText::new("Import from LM Studio").strong().small());
        ui.add_space(2.0);
        ui.label(
            RichText::new(format!(
                "Models served at {}  (LM Studio must be running)",
                backends::lmstudio_api_base()
            ))
            .small()
            .weak(),
        );
        ui.add_space(6.0);

        let (models, done) = {
            let s = self.state.lock().unwrap();
            (s.lmstudio_models.clone(), s.lmstudio_scan_done)
        };

        if !done {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.label(RichText::new("Scanning for LM Studio models…").small().weak());
            });
            return;
        }

        if models.is_empty() {
            ui.label(
                RichText::new(
                    "No LM Studio models found. Install LM Studio and download at least one model.",
                )
                .small()
                .weak(),
            );
            return;
        }

        let api_base = backends::lmstudio_api_base();

        for model in &models {
            let size_gb = model.size_bytes as f64 / 1_073_741_824.0;
            let display_name = if model.quant.is_empty() {
                model.name.clone()
            } else {
                format!("{} ({})", model.name, model.quant)
            };
            // Derive the model identifier used in API calls: name:quant
            let model_id = if model.quant.is_empty() {
                model.name.to_lowercase().replace(' ', "-")
            } else {
                format!(
                    "{}:{}",
                    model.name.to_lowercase().replace(' ', "-"),
                    model.quant.to_lowercase()
                )
            };
            // Check if already configured
            let already = self
                .config
                .models
                .iter()
                .any(|m| m.ollama_base == api_base && m.ollama_model == model_id);

            ui.push_id(&model.path, |ui| {
                ui.group(|ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&display_name).strong().small());
                        ui.label(
                            RichText::new(format!("{size_gb:.1} GB"))
                                .small()
                                .weak()
                                .color(Color32::from_rgb(140, 140, 155)),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if already {
                                ui.label(
                                    RichText::new("✓ Imported").small().color(Color32::GREEN),
                                );
                            } else if ui.small_button("Import").clicked() {
                                self.do_add_backend_model(
                                    ctx.clone(),
                                    model.name.clone(),
                                    model_id,
                                    api_base.clone(),
                                    BackendType::OpenAiCompat,
                                    None,
                                );
                            }
                        });
                    });
                });
            });
            ui.add_space(3.0);
        }
    }
}
