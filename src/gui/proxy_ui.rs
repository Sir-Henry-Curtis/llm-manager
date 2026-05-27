//! Proxy controls bar, database URL save, and Ollama error banner.

use crate::config::{config_path, data_dir, AppConfig};
use egui::{Align, Color32, Layout, RichText};

use super::LLMManagerApp;

impl LLMManagerApp {
    pub(super) fn draw_proxy_controls(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        let (running, starting, stopping, proxy_url, admin_ui_healthy) = {
            let s = self.state.lock().unwrap();
            let url = format!("http://{}:{}", s.proxy_host, s.proxy_port);
            (
                s.litellm_pid_alive,
                s.litellm_starting,
                s.litellm_stopping,
                url,
                s.admin_ui_healthy,
            )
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
                let open_ui_btn = ui
                    .add_enabled(running, egui::Button::new("Open UI"))
                    .on_disabled_hover_text("Start the proxy to open the admin UI");
                if open_ui_btn.clicked() {
                    let _ = open::that(&ui_url);
                }
                if admin_ui_healthy {
                    super::led(ui, Color32::GREEN);
                } else if has_db {
                    super::led_off(ui, Color32::YELLOW);
                } else {
                    super::led_off(ui, Color32::GRAY);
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
                if ui
                    .small_button(if self.key_revealed { "Hide" } else { "Reveal" })
                    .clicked()
                {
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
                    super::led(ui, Color32::GREEN);
                    ui.label(
                        RichText::new("Admin UI live — open it with the button above").small(),
                    );
                } else if has_db {
                    super::led_off(ui, Color32::YELLOW);
                    let kind = if self.db_url.starts_with("sqlite") {
                        "SQLite"
                    } else {
                        "PostgreSQL"
                    };
                    ui.label(
                        RichText::new(format!(
                            "{kind} configured — start proxy to activate admin UI"
                        ))
                        .small()
                        .weak(),
                    );
                } else {
                    super::led_off(ui, Color32::GRAY);
                    ui.label(
                        RichText::new(
                            "Admin UI disabled — configure a database URL below",
                        )
                        .small()
                        .weak(),
                    );
                }
            });
            {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("DATABASE_URL:").small());
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.db_url)
                            .hint_text(
                                "postgresql://user:pass@localhost/litellm  or  sqlite:///path/litellm.db",
                            )
                            .desired_width(340.0)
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
                    let sqlite_path = data_dir().join("litellm.db");
                    let sqlite_url = format!("sqlite:///{}", sqlite_path.display());
                    if ui
                        .small_button("Use local SQLite")
                        .on_hover_text(format!(
                            "Fills in {sqlite_url}\n\
                             Enables usage stats; virtual keys require PostgreSQL"
                        ))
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

    pub(super) fn save_db_url(&mut self) {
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
                        ui.label(
                            RichText::new(&msg).color(Color32::LIGHT_RED).small(),
                        );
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
