//! Repair banner.

use egui::{Align, Color32, Layout, RichText};

use super::{LLMManagerApp, SettingsTab};

impl LLMManagerApp {
    /// Amber banner shown when the startup component check finds something missing.
    /// Disappears once all components pass or the user dismisses it.
    pub(super) fn draw_repair_banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (health, dismissed) = {
            let s = self.state.lock().unwrap();
            (s.install_health.clone(), s.repair_dismissed)
        };
        let Some(health) = health else { return };
        if dismissed {
            return;
        }
        let missing = health.missing();
        if missing.is_empty() {
            return;
        }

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
                        if ui
                            .small_button("×")
                            .on_hover_text("Dismiss until next launch")
                            .clicked()
                        {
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

    /// Blue update-available banner.  Shows download progress, then a
    /// "Restart to Apply" button once the staged binary is ready.
    pub(super) fn draw_update_banner(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (info, downloading, staged, err) = {
            let s = self.state.lock().unwrap();
            (
                s.update_info.clone(),
                s.update_downloading,
                s.update_staged,
                s.update_error.clone(),
            )
        };

        // Nothing to show unless an update was found or a staged binary exists.
        if info.is_none() && !staged {
            return;
        }

        let version = info.as_ref().map(|i| i.version.as_str()).unwrap_or("?");
        let frame_color = Color32::from_rgb(40, 80, 140);

        egui::Frame::new()
            .fill(frame_color)
            .inner_margin(egui::Margin::symmetric(10, 6))
            .corner_radius(egui::CornerRadius::same(4))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if staged {
                        ui.label(
                            RichText::new(format!("↑ v{version} downloaded and verified."))
                                .color(Color32::WHITE)
                                .small(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    !downloading,
                                    egui::Button::new(
                                        RichText::new("Restart to Apply").small(),
                                    ),
                                )
                                .clicked()
                            {
                                self.do_apply_update();
                            }
                        });
                    } else if downloading {
                        ui.add(egui::Spinner::new().size(12.0));
                        ui.label(
                            RichText::new(format!("Downloading v{version}…"))
                                .color(Color32::WHITE)
                                .small(),
                        );
                    } else {
                        ui.label(
                            RichText::new(format!("↑ llm-manager v{version} is available."))
                                .color(Color32::WHITE)
                                .small(),
                        );
                        if let Some(e) = &err {
                            ui.label(
                                RichText::new(format!("✗ {e}"))
                                    .color(Color32::LIGHT_RED)
                                    .small(),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button(RichText::new("Skip").small())
                                .clicked()
                            {
                                self.state.lock().unwrap().update_info = None;
                            }
                            if ui
                                .button(RichText::new("Download").small())
                                .clicked()
                            {
                                self.do_download_update(ctx.clone());
                            }
                        });
                    }
                });
            });
        ui.add_space(4.0);
    }
}
