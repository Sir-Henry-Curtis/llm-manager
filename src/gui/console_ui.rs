//! The always-visible resizable console panel at the bottom of the window.

use crate::stats;
use egui::{Align, Color32, Layout, RichText};

use super::{LLMManagerApp, LogLevel};

impl LLMManagerApp {
    /// Draw the unified console panel — level/keyword filters, scrollable line
    /// output, and a stdin input bar wired to the active subprocess.
    pub(super) fn draw_console_panel(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) {
        // Header row: title, line count, filter controls, clear button
        ui.horizontal(|ui| {
            let line_count = self.state.lock().unwrap().console.line_count();
            ui.label(RichText::new("Console").strong().small());
            if line_count > 0 {
                ui.label(RichText::new(format!("({line_count})")).weak().small());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Clear").clicked() {
                    self.state.lock().unwrap().console.clear();
                }
                if !self.log_model_filter.is_empty() && ui.small_button("×").clicked() {
                    self.log_model_filter.clear();
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.log_model_filter)
                        .hint_text("filter…")
                        .desired_width(110.0)
                        .font(egui::TextStyle::Monospace),
                );
                ui.label(RichText::new("Filter:").small());
                ui.separator();
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Error, "ERR");
                ui.selectable_value(
                    &mut self.log_level_filter,
                    LogLevel::Warning,
                    "WRN",
                );
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Info, "INFO");
                ui.selectable_value(&mut self.log_level_filter, LogLevel::All, "All");
                ui.label(RichText::new("Level:").small());
            });
        });

        ui.separator();

        // Reserve space for the input bar at the bottom
        let input_bar_height = 26.0;
        let scroll_height = (ui.available_height() - input_bar_height - 4.0).max(40.0);

        // Collect + filter lines while holding the lock as briefly as possible
        let level_filter = self.log_level_filter.clone();
        let model_filter = self.log_model_filter.to_lowercase();

        let lines: Vec<(String, Color32)> = {
            let s = self.state.lock().unwrap();
            s.console
                .lines()
                .filter(|line| {
                    let level = stats::classify_level(line);
                    let level_ok = match level_filter {
                        LogLevel::All => true,
                        LogLevel::Info => level == "INFO",
                        LogLevel::Warning => level == "WARNING",
                        LogLevel::Error => level == "ERROR",
                    };
                    let model_ok = model_filter.is_empty()
                        || line.to_lowercase().contains(&model_filter);
                    level_ok && model_ok
                })
                .map(|line| {
                    let color = match stats::classify_level(line) {
                        "ERROR" => Color32::from_rgb(220, 80, 80),
                        "WARNING" => Color32::from_rgb(210, 160, 50),
                        _ => Color32::from_rgb(160, 160, 165),
                    };
                    (line.clone(), color)
                })
                .collect()
        };

        egui::ScrollArea::vertical()
            .id_salt("console_scroll")
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                if lines.is_empty() {
                    ui.label(
                        RichText::new("No output yet.").weak().small().italics(),
                    );
                } else {
                    for (line, color) in &lines {
                        ui.label(
                            RichText::new(line.as_str())
                                .monospace()
                                .size(10.5)
                                .color(*color),
                        );
                    }
                }
            });

        // stdin input bar
        ui.add_space(2.0);
        let stdin_active = self.state.lock().unwrap().console.stdin_active();
        ui.horizontal(|ui| {
            let hint = if stdin_active {
                "Type response and press Enter…"
            } else {
                "No active subprocess"
            };
            let resp = ui.add_enabled(
                stdin_active,
                egui::TextEdit::singleline(&mut self.console_input)
                    .hint_text(hint)
                    .desired_width(ui.available_width() - 56.0)
                    .font(egui::TextStyle::Monospace),
            );
            // Send on Enter (single-line TextEdit loses focus on Enter)
            if stdin_active
                && resp.lost_focus()
                && ctx.input(|i| i.key_pressed(egui::Key::Enter))
            {
                let line = std::mem::take(&mut self.console_input);
                self.state.lock().unwrap().console.send_input(line);
                resp.request_focus();
            }
            if ui
                .add_enabled(stdin_active, egui::Button::new("Send"))
                .clicked()
            {
                let line = std::mem::take(&mut self.console_input);
                self.state.lock().unwrap().console.send_input(line);
            }
        });
    }
}
