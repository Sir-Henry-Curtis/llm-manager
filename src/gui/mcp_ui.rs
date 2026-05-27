//! MCP server list, add-form, and remove action.

use crate::config::{config_path, McpServerConfig};
use egui::{Align, Color32, Layout, RichText};

use super::{LLMManagerApp, McpTransport};

impl LLMManagerApp {
    pub(super) fn draw_mcp_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(
            RichText::new("MCP Servers").size(16.0).strong(),
        )
        .default_open(!self.config.mcp_servers.is_empty())
        .show(ui, |ui| {
            ui.add_space(4.0);

            // List existing servers
            let servers: Vec<McpServerConfig> = self.config.mcp_servers.clone();
            if servers.is_empty() {
                ui.label(
                    RichText::new("No MCP servers configured.").weak().small(),
                );
            } else {
                for server in &servers {
                    ui.push_id(&server.name, |ui| {
                        ui.group(|ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&server.name).strong());
                                if let Some(url) = &server.url {
                                    ui.label(
                                        RichText::new(format!("HTTP  {url}"))
                                            .monospace()
                                            .small()
                                            .weak(),
                                    );
                                } else if let Some(cmd) = &server.command {
                                    let args_str = server.args.join(" ");
                                    ui.label(
                                        RichText::new(format!(
                                            "stdio  {cmd}  {args_str}"
                                        ))
                                        .monospace()
                                        .small()
                                        .weak(),
                                    );
                                }
                                ui.with_layout(
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if ui.small_button("Remove").clicked() {
                                            self.state
                                                .lock()
                                                .unwrap()
                                                .pending_remove_mcp =
                                                Some(server.name.clone());
                                        }
                                    },
                                );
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
                ui.selectable_value(
                    &mut self.mcp_new_transport,
                    McpTransport::Http,
                    "HTTP",
                );
                ui.selectable_value(
                    &mut self.mcp_new_transport,
                    McpTransport::Stdio,
                    "stdio",
                );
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
                                .hint_text(
                                    "--root /home/user  (space-separated)",
                                )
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

            if ui
                .add_enabled(can_add, egui::Button::new("Add Server"))
                .clicked()
            {
                let name = self.mcp_new_name.trim().to_string();
                if self.config.mcp_servers.iter().any(|m| m.name == name) {
                    self.mcp_add_error =
                        Some(format!("Server '{name}' already exists."));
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
                            command: Some(
                                self.mcp_new_command.trim().to_string(),
                            ),
                            args: self
                                .mcp_new_args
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

    pub(super) fn do_add_mcp_server(
        &mut self,
        _name: String,
        server: McpServerConfig,
    ) {
        self.config.mcp_servers.push(server);
        let _ = self.config.save(&config_path());
    }

    pub(super) fn do_remove_mcp_server(&mut self, name: String) {
        self.config.mcp_servers.retain(|s| s.name != name);
        let _ = self.config.save(&config_path());
    }

    pub(super) fn do_remove_model(&mut self, name: String) {
        self.config.models.retain(|m| m.name != name);
        let _ = self.config.save(&config_path());
        let mut s = self.state.lock().unwrap();
        s.models.retain(|m| m.name != name);
    }
}
