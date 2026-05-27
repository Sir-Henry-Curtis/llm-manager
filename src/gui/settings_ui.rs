//! Settings window — Components / Server / Advanced tabs.

use crate::config::{config_path, data_dir};
use crate::setup;
use egui::{Align, Color32, Layout, RichText};

use super::{background::start_component_check, LLMManagerApp, SettingsTab};

impl LLMManagerApp {
    pub(super) fn draw_settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        egui::Window::new("⚙  Settings")
            .open(&mut open)
            .resizable(true)
            .min_width(480.0)
            .min_height(300.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Components,
                        "Components",
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Server,
                        "Server",
                    );
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::Advanced,
                        "Advanced",
                    );
                });
                ui.separator();
                ui.add_space(4.0);

                match self.settings_tab {
                    SettingsTab::Components => {
                        self.draw_settings_components(ui, ctx)
                    }
                    SettingsTab::Server => self.draw_settings_server(ui, ctx),
                    SettingsTab::Advanced => self.draw_settings_advanced(ui),
                }
            });
        self.show_settings = open;
    }

    fn draw_settings_components(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        let health = self.state.lock().unwrap().install_health.clone();

        ui.horizontal(|ui| {
            ui.label(RichText::new("Component Status").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Check All").clicked() {
                    // Re-run the component check
                    start_component_check(
                        std::sync::Arc::clone(&self.state),
                        ctx.clone(),
                    );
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
                            ui.label(
                                RichText::new("✓ OK").color(Color32::GREEN).small(),
                            );
                        } else if *required {
                            ui.label(
                                RichText::new("✗ Missing")
                                    .color(Color32::LIGHT_RED)
                                    .small(),
                            );
                        } else {
                            ui.label(
                                RichText::new("! Missing")
                                    .color(Color32::YELLOW)
                                    .small(),
                            );
                        }
                        let ver = if info.version.is_empty() {
                            "—"
                        } else {
                            &info.version
                        };
                        ui.label(
                            RichText::new(ver).monospace().small().weak(),
                        );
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
            let sqlite_url =
                format!("sqlite:///{}", data_dir().join("litellm.db").display());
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
        });
    }

    fn draw_settings_advanced(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Advanced").strong().small());
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Additional options will appear here in a future release.",
            )
            .weak()
            .small(),
        );

        ui.add_space(12.0);
        let log_path = data_dir().join("llm-manager.log");
        ui.horizontal(|ui| {
            ui.label(RichText::new("App log:").small().weak());
            ui.label(
                RichText::new(log_path.display().to_string())
                    .monospace()
                    .small()
                    .weak(),
            );
            if ui.small_button("Open folder").clicked() {
                let _ = open::that(data_dir());
            }
        });
        ui.add_space(4.0);
        let config_p = config_path();
        ui.horizontal(|ui| {
            ui.label(RichText::new("Config:").small().weak());
            ui.label(
                RichText::new(config_p.display().to_string())
                    .monospace()
                    .small()
                    .weak(),
            );
        });
    }
}
