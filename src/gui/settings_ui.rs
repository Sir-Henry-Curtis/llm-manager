//! Settings window — Components / Server / Backend Models / Advanced tabs.

use crate::config::{config_path, data_dir};
use crate::setup;
use egui::{Align, Color32, Layout, RichText};

use super::{background::start_component_check, LLMManagerApp, PgSetupState, SettingsTab};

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
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Server, "Server");
                    ui.selectable_value(
                        &mut self.settings_tab,
                        SettingsTab::BackendModels,
                        "Backend Models",
                    );
                    ui.selectable_value(&mut self.settings_tab, SettingsTab::Advanced, "Advanced");
                });
                ui.separator();
                ui.add_space(4.0);

                match self.settings_tab {
                    SettingsTab::Components => self.draw_settings_components(ui, ctx),
                    SettingsTab::Server => self.draw_settings_server(ui, ctx),
                    SettingsTab::BackendModels => self.draw_backends_section(ui, ctx),
                    SettingsTab::Advanced => self.draw_settings_advanced(ui),
                }
            });
        self.show_settings = open;
    }

    fn draw_settings_components(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (health, llama_installing) = {
            let s = self.state.lock().unwrap();
            (s.install_health.clone(), s.llama_installing)
        };

        ui.horizontal(|ui| {
            ui.label(RichText::new("Component Status").strong());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Check All").clicked() {
                    // Re-run the component check
                    start_component_check(std::sync::Arc::clone(&self.state), ctx.clone());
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
                ("llama-server", &health.llama_server, false),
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
                        let ver = if info.version.is_empty() {
                            "—"
                        } else {
                            &info.version
                        };
                        ui.label(RichText::new(ver).monospace().small().weak());
                        if !info.is_ok {
                            if *name == "llama-server" {
                                // llama-server has its own install path (not do_repair)
                                if llama_installing {
                                    ui.add(egui::Spinner::new().size(12.0));
                                } else if ui.small_button("Install").clicked() {
                                    self.do_install_llama_server(ctx.clone());
                                }
                            } else if *required && ui.small_button("Reinstall").clicked() {
                                self.do_repair(ctx.clone());
                            }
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

        // ── Database / PostgreSQL ─────────────────────────────────────────────
        ui.label(RichText::new("PostgreSQL").strong().small());
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "Required for the LiteLLM admin UI and virtual API keys. \
                 Click 'Set up PostgreSQL' to auto-install an embedded instance \
                 (~350 MB download, no admin rights required). \
                 Or enter a connection URL manually for an existing PostgreSQL server.",
            )
            .small()
            .weak(),
        );
        ui.add_space(6.0);

        // Status / action row
        let pg_state = self.state.lock().unwrap().pg_setup.clone();
        let busy = matches!(pg_state, PgSetupState::Working(_));

        ui.horizontal(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new("Set up PostgreSQL"))
                .on_hover_text(
                    "Detects or installs an embedded PostgreSQL instance automatically. \
                     Downloads ~350 MB on first run; no admin rights required.",
                )
                .clicked()
            {
                self.do_setup_postgres(ctx.clone());
            }
            if ui.button("Open Download Page").clicked() {
                self.do_download_postgres(ctx.clone());
            }

            match &pg_state {
                PgSetupState::Idle => {}
                PgSetupState::Working(msg) => {
                    ui.add(egui::Spinner::new());
                    ui.label(RichText::new(msg).small().weak());
                }
                PgSetupState::PostgresFound => {
                    ui.label(
                        RichText::new(
                            "✓ PostgreSQL found on port 5432 — enter your connection URL below.",
                        )
                        .small()
                        .color(Color32::GREEN),
                    );
                }
                PgSetupState::Ready(msg) => {
                    if let Ok(fresh) = crate::config::AppConfig::load(&config_path()) {
                        self.db_url = fresh.server.database_url.clone().unwrap_or_default();
                        self.config = fresh;
                    }
                    ui.label(
                        RichText::new(format!("✓ {msg}"))
                            .small()
                            .color(Color32::GREEN),
                    );
                }
                PgSetupState::Failed(err) => {
                    ui.label(
                        RichText::new(format!("✗ {err}"))
                            .small()
                            .color(Color32::LIGHT_RED),
                    );
                }
            }
        });

        ui.add_space(6.0);

        // Manual URL override field
        ui.horizontal(|ui| {
            ui.label(RichText::new("DATABASE_URL:").small().weak());
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.db_url)
                    .hint_text("postgresql://user:pass@localhost:5432/litellm")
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
    }

    fn draw_settings_advanced(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Advanced").strong().small());
        ui.add_space(8.0);

        // ── OS Integration ────────────────────────────────────────────────────
        ui.label(RichText::new("OS Integration").strong().small());
        ui.add_space(4.0);

        // Launch at login
        let mut launch_at_login = self.config.launch_at_login;
        if ui
            .checkbox(&mut launch_at_login, "Launch at login")
            .on_hover_text(
                "Register llm-manager to start automatically when you log in.\n\
                 The proxy will be available before you open any window.",
            )
            .changed()
        {
            match crate::autostart::set_autostart(launch_at_login) {
                Ok(()) => {
                    self.config.launch_at_login = launch_at_login;
                    let _ = self.config.save(&config_path());
                }
                Err(e) => {
                    tracing::warn!("Autostart toggle failed: {e}");
                }
            }
        }

        ui.add_space(4.0);

        // Start minimized
        let mut start_minimized = self.config.start_minimized;
        if ui
            .checkbox(&mut start_minimized, "Start minimized to tray")
            .on_hover_text(
                "Hide the main window on launch when the proxy is already running.\n\
                 Click the tray icon to show the window.",
            )
            .changed()
        {
            self.config.start_minimized = start_minimized;
            let _ = self.config.save(&config_path());
        }

        // Explain tray availability
        #[cfg(target_os = "linux")]
        {
            ui.add_space(4.0);
            ui.label(
                RichText::new(
                    "ⓘ System tray requires libappindicator3 on Linux. \
                     Start minimized has no effect without a tray icon.",
                )
                .small()
                .weak(),
            );
        }

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        // ── Diagnostics ───────────────────────────────────────────────────────
        ui.label(RichText::new("Diagnostics").strong().small());
        ui.add_space(4.0);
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

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        // ── Export ────────────────────────────────────────────────────────────
        ui.label(RichText::new("Export").strong().small());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui
                .button("Export Docker Compose")
                .on_hover_text(
                    "Write docker-compose.yml + litellm_config.yaml to the data folder.\n\
                     Run with: docker compose up -d",
                )
                .clicked()
            {
                let cfg = self.config.clone();
                match crate::config::generate_litellm_yaml(&cfg) {
                    Ok(yaml) => {
                        let dir = data_dir();
                        let compose = crate::config::generate_docker_compose(&cfg);
                        let _ = std::fs::write(dir.join("docker-compose.yml"), &compose);
                        let _ = std::fs::write(dir.join("litellm_config.yaml"), &yaml);
                        self.state.lock().unwrap().console.push_line(format!(
                            "✓ Docker Compose files written to {}",
                            dir.display()
                        ));
                        let _ = open::that(&dir);
                    }
                    Err(e) => {
                        self.state
                            .lock()
                            .unwrap()
                            .console
                            .push_line(format!("✗ Export failed: {e}"));
                    }
                }
            }
        });
        ui.label(
            RichText::new("Opens the data folder after writing.")
                .small()
                .weak(),
        );
    }
}
