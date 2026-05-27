//! Setup section and repair banner.

use egui::{Align, Color32, Layout, RichText};

use super::{LLMManagerApp, SettingsTab};

impl LLMManagerApp {
    pub(super) fn draw_setup_section(&self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let (ready, in_progress) = {
            let s = self.state.lock().unwrap();
            (s.setup_ready, s.setup_in_progress)
        };

        egui::CollapsingHeader::new(RichText::new("LiteLLM Setup").size(16.0).strong())
            .default_open(!ready)
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ready {
                        super::led(ui, Color32::GREEN);
                        ui.label(
                            RichText::new("Environment ready — uv, venv, and LiteLLM installed.")
                                .color(Color32::GREEN),
                        );
                    } else if in_progress {
                        ui.add(egui::Spinner::new());
                        ui.label("Setup in progress — see console below…");
                    } else {
                        super::led_off(ui, Color32::LIGHT_RED);
                        ui.label(
                            RichText::new("Environment not set up.")
                                .color(Color32::LIGHT_RED),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !in_progress && ui.button("Run Setup").clicked() {
                            self.do_setup(ctx.clone());
                        }
                    });
                });
            });
    }

    /// Amber banner shown when the startup component check finds something missing.
    /// Disappears once all components pass or the user dismisses it.
    pub(super) fn draw_repair_banner(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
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
                    ui.label(
                        RichText::new("⚠").color(Color32::from_rgb(255, 180, 30)),
                    );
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
}
