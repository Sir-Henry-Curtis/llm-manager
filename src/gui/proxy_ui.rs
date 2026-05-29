//! Proxy controls bar and Ollama error banner.

use crate::config::{config_path, AppConfig};
use egui::{Align, Color32, Layout, RichText};

use super::LLMManagerApp;

impl LLMManagerApp {
    pub(super) fn draw_proxy_controls(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (running, starting, stopping, proxy_url) = {
            let s = self.state.lock().unwrap();
            let url = format!("http://{}:{}", s.proxy_host, s.proxy_port);
            (
                s.litellm_pid_alive,
                s.litellm_starting,
                s.litellm_stopping,
                url,
            )
        };

        let ui_url = format!("{proxy_url}/ui");
        let docs_url = format!("{proxy_url}/docs");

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
                if ui
                    .add_enabled(start_ok, egui::Button::new("Start"))
                    .clicked()
                {
                    self.do_start(ctx.clone());
                }
                if ui.add_enabled(stop_ok, egui::Button::new("Stop")).clicked() {
                    self.do_stop(ctx.clone());
                }
                if ui
                    .add_enabled(running, egui::Button::new("Restart"))
                    .clicked()
                {
                    self.do_restart(ctx.clone());
                }
                ui.separator();
                let open_ui_btn = ui
                    .add_enabled(running, egui::Button::new("Open UI"))
                    .on_disabled_hover_text("Start the proxy to open the admin UI");
                if open_ui_btn.clicked() {
                    self.do_open_admin_ui(ctx.clone(), ui_url.clone());
                }
                if ui.button("API Docs").clicked() {
                    let _ = open::that(&docs_url);
                }
            });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                let api_font_size = 13.5;
                ui.label(RichText::new("API key:").weak().size(api_font_size));
                let key = &self.config.server.api_key;
                let display = if self.key_revealed {
                    key.clone()
                } else {
                    format!("{}…", &key[..8.min(key.len())])
                };
                ui.label(RichText::new(&display).monospace().size(api_font_size));
                if ui
                    .button(RichText::new(if self.key_revealed {
                        "Hide"
                    } else {
                        "Reveal"
                    }))
                    .clicked()
                {
                    self.key_revealed = !self.key_revealed;
                }
                if ui.button(RichText::new("Copy")).clicked() {
                    ui.ctx().copy_text(key.clone());
                }
                ui.label(
                    RichText::new("(Bearer token + /ui password)")
                        .weak()
                        .size(12.0),
                );
            });
        });
    }

    pub(super) fn save_db_url(&mut self) {
        let url = self.db_url.trim().to_string();
        if url.is_empty() {
            return;
        }
        self.config.server.database_url = Some(url.clone());
        if let Err(e) = self.config.save(&config_path()) {
            self.state
                .lock()
                .unwrap()
                .console
                .push_line(format!("✗ Failed to save config: {e}"));
        } else if let Ok(fresh) = AppConfig::load(&config_path()) {
            self.config = fresh;
        }
    }

    pub(super) fn draw_ollama_error_banner(&self, ui: &mut egui::Ui) {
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
}
