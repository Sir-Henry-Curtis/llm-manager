//! The always-visible resizable console panel at the bottom of the window.

use crate::stats;
use egui::{Align, Color32, Layout, RichText};

use super::{LLMManagerApp, LogLevel};

impl LLMManagerApp {
    /// Draw the unified console panel — level/keyword filters, scrollable line
    /// output, and a stdin input bar wired to the active subprocess.
    pub(super) fn draw_console_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        // ── Collect filtered lines + raw total count in a single lock ─────────
        let level_filter = self.log_level_filter.clone();
        let model_filter = self.log_model_filter.to_lowercase();

        let (total_count, lines): (usize, Vec<String>) = {
            let s = self.state.lock().unwrap();
            let total = s.console.line_count();
            let filtered = s
                .console
                .lines()
                .filter(|line| {
                    let level = stats::classify_level(line);
                    let level_ok = match level_filter {
                        LogLevel::All => true,
                        LogLevel::Info => level == "INFO",
                        LogLevel::Warning => level == "WARNING",
                        LogLevel::Error => level == "ERROR",
                    };
                    let model_ok =
                        model_filter.is_empty() || line.to_lowercase().contains(&model_filter);
                    level_ok && model_ok
                })
                .map(|line| plain_log_line(line))
                .collect();
            (total, filtered)
        };

        // ── Update unread-line counter ────────────────────────────────────────
        if total_count > self.console_prev_line_count {
            let new = total_count - self.console_prev_line_count;
            if !self.console_at_bottom {
                self.console_unread_count += new;
            }
            self.console_prev_line_count = total_count;
        }

        // ── Header row ───────────────────────────────────────────────────────
        ui.horizontal(|ui| {
            ui.label(RichText::new("Console").strong().small());
            if total_count > 0 {
                ui.label(RichText::new(format!("({total_count})")).weak().small());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.small_button("Clear").clicked() {
                    self.state.lock().unwrap().console.clear();
                    self.console_unread_count = 0;
                    self.console_prev_line_count = 0;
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
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Warning, "WRN");
                ui.selectable_value(&mut self.log_level_filter, LogLevel::Info, "INFO");
                ui.selectable_value(&mut self.log_level_filter, LogLevel::All, "All");
                ui.label(RichText::new("Level:").small());
                ui.separator();

                // "▼ N new" badge — shown when scrolled up and new lines arrive
                if self.console_unread_count > 0 {
                    let label = format!("▼ {} new", self.console_unread_count);
                    if ui
                        .add(
                            egui::Button::new(RichText::new(label).small().color(Color32::WHITE))
                                .fill(Color32::from_rgb(60, 120, 200)),
                        )
                        .clicked()
                    {
                        self.console_scroll_to_bottom = true;
                        self.console_unread_count = 0;
                    }
                    ui.separator();
                }
            });
        });

        ui.separator();

        let pointer_selecting = ctx.input(|i| i.pointer.primary_down());
        let input_height = 28.0;
        let scroll_height = (ui.available_height() - input_height - 4.0).max(48.0);
        let scroll_out = egui::ScrollArea::vertical()
            .id_salt("console_scroll")
            .auto_shrink([false, false])
            .stick_to_bottom(self.console_at_bottom && !pointer_selecting)
            .max_height(scroll_height)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if lines.is_empty() {
                    ui.label(
                        RichText::new("No output yet.")
                            .monospace()
                            .color(Color32::DARK_GRAY),
                    );
                } else {
                    for line in &lines {
                        let color = match stats::classify_level(line) {
                            "ERROR" => Color32::from_rgb(220, 80, 80),
                            "WARNING" => Color32::from_rgb(200, 160, 60),
                            _ => Color32::from_rgb(160, 160, 165),
                        };
                        ui.add(
                            egui::Label::new(RichText::new(line).monospace().color(color))
                                .selectable(true),
                        );
                    }
                }
            });

        // Smart-scroll state update
        let content_h = scroll_out.content_size.y;
        let inner_h = scroll_out.inner_rect.height();
        let now_at_bottom =
            content_h <= inner_h || scroll_out.state.offset.y >= content_h - inner_h - 10.0;

        if !pointer_selecting {
            if now_at_bottom && !self.console_at_bottom {
                self.console_unread_count = 0;
            }
            self.console_at_bottom = now_at_bottom;
        }

        // Programmatic jump triggered by the "▼ N new" button
        if self.console_scroll_to_bottom {
            self.console_scroll_to_bottom = false;
            let bottom_offset = (content_h - inner_h).max(0.0);
            let mut state = scroll_out.state.clone();
            state.offset.y = bottom_offset;
            state.store(ctx, scroll_out.id);
            ctx.request_repaint();
        }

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

            if resp.has_focus() {
                let go_up =
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp));
                let go_down =
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown));

                if go_up && !self.console_history.is_empty() {
                    let next = self
                        .console_history_idx
                        .map(|i| (i + 1).min(self.console_history.len() - 1))
                        .unwrap_or(0);
                    self.console_history_idx = Some(next);
                    let e = &self.console_history[self.console_history.len() - 1 - next];
                    self.console_input = e.clone();
                }
                if go_down {
                    match self.console_history_idx {
                        None => {}
                        Some(0) => {
                            self.console_history_idx = None;
                            self.console_input.clear();
                        }
                        Some(idx) => {
                            let n = idx - 1;
                            self.console_history_idx = Some(n);
                            let e = &self.console_history[self.console_history.len() - 1 - n];
                            self.console_input = e.clone();
                        }
                    }
                }
            }

            if stdin_active && resp.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                let line = std::mem::take(&mut self.console_input);
                push_history(&mut self.console_history, line.clone());
                self.console_history_idx = None;
                self.state.lock().unwrap().console.send_input(line);
                resp.request_focus();
            }
            if ui
                .add_enabled(stdin_active, egui::Button::new("Send"))
                .clicked()
            {
                let line = std::mem::take(&mut self.console_input);
                push_history(&mut self.console_history, line.clone());
                self.console_history_idx = None;
                self.state.lock().unwrap().console.send_input(line);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn plain_log_line(line: &str) -> String {
    if super::ansi::has_escapes(line) {
        super::ansi::parse_line(line)
            .into_iter()
            .map(|seg| seg.text)
            .collect()
    } else {
        line.to_string()
    }
}

/// Push `line` to history, skipping duplicates and capping at 200 entries.
fn push_history(history: &mut Vec<String>, line: String) {
    if line.is_empty() {
        return;
    }
    if history.last().map(|s| s.as_str()) == Some(&line) {
        return;
    }
    history.push(line);
    if history.len() > 200 {
        history.remove(0);
    }
}
