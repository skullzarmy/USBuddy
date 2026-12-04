//! All UI views for the USBuddy installer GUI, built on `crate::ui_kit`.
//! Designed for calm hierarchy, instant scannability, zero raw emoji tofu,
//! collapsible log drawer, auto-loaded catalog, and clear linear wizard flow.

use std::{path::PathBuf, sync::Arc};

use eframe::egui::{
    self, Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, Stroke, Ui, Vec2,
};
use usbuddy_core::{
    catalog::ModelEntry,
    compiled_version,
    diag::MAX_DOWNLOAD_CONCURRENCY,
    engine::{EngineSelection, EngineTarget},
    ram::FitBand,
    voice::{
        DriveProfile, DriveProfileConfig, NeedleReplyMode, VoiceEngineKind, VoiceRole,
        curated_voice_models, download_voice_model_with_progress,
        install_voice_engine_with_progress, installed_voice_models, remove_voice_model,
        voice_engine_statuses,
    },
};

use crate::{
    App, ConcurrencyMode, DEFAULT_CATALOG_URL, EngineJobProgress, Job, ModelCategoryFilter, Page,
    QueueItem, QueueStatus, RamPreviewTarget, Readiness, VoiceRoleFilter, VoiceTargetChoice,
    format_bytes, format_duration_secs, format_path, launcher_filename_for_host, preview_model_fit,
    ui_kit::{
        ACCENT, ACCENT_BG, ACCENT_LIGHT, BG_CANVAS, BG_CARD, BG_INPUT, BG_RAIL, BG_ROW, BORDER,
        BORDER_STRONG, DANGER, DANGER_BG, PURPLE, PURPLE_BG, SUCCESS, SUCCESS_BG, TEXT_MUTED,
        TEXT_PRIMARY, TEXT_SECONDARY, WARNING, WARNING_BG, filter_chip, ghost_remove_button,
        list_row, micro_chip, pill, primary_button, row_action_button, secondary_button,
        section_card, selectable_tile, wizard_footer,
    },
    wizard::{UiMode, WizardStep},
};

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drain_jobs();
        self.poll_drive_presence();
        if self.job_running
            || self.queue.has_active_work()
            || self.storage_probe_rx.is_some()
            || self.screenshot_dir.is_some()
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(120));
        } else if !self.drive.trim().is_empty() {
            // Keep watching for USB unmount / pull / replug even while idle.
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(1250));
        }

        self.render_nav_rail(ui);
        self.render_bottom_bar_and_log(ui);
        self.render_main(ui);

        self.step_debug_screenshots(ui.ctx());
    }
}

impl App {
    fn step_debug_screenshots(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.screenshot_dir.clone() else {
            return;
        };
        #[derive(Clone, Copy)]
        enum ShotTarget {
            GuidedStart,
            GuidedRecipeHa,
            GuidedInstallHa,
            AdvancedModels,
            AdvancedVoice,
        }
        const SHOTS: [(ShotTarget, &str); 5] = [
            (ShotTarget::GuidedStart, "01_guided_start.png"),
            (ShotTarget::GuidedRecipeHa, "02_guided_recipe_ha.png"),
            (ShotTarget::GuidedInstallHa, "03_guided_install_ha.png"),
            (ShotTarget::AdvancedModels, "04_advanced_models.png"),
            (ShotTarget::AdvancedVoice, "05_advanced_voice.png"),
        ];

        let apply_shot = |app: &mut App, t: ShotTarget| match t {
            ShotTarget::GuidedStart => {
                app.ui_mode = UiMode::Guided;
                app.current_page = Page::Setup;
                app.wizard_step = WizardStep::Start;
            }
            ShotTarget::GuidedRecipeHa => {
                app.ui_mode = UiMode::Guided;
                app.current_page = Page::Setup;
                app.drive_profile = DriveProfile::HomeAssistant;
                app.ram_preview = RamPreviewTarget::Pi4_4Gb;
                app.sync_wizard_recipe_defaults();
                app.wizard_step = WizardStep::Recipe;
            }
            ShotTarget::GuidedInstallHa => {
                app.ui_mode = UiMode::Guided;
                app.current_page = Page::Setup;
                app.drive_profile = DriveProfile::HomeAssistant;
                app.ram_preview = RamPreviewTarget::Pi4_4Gb;
                app.wizard_step = WizardStep::Install;
            }
            ShotTarget::AdvancedModels => {
                app.ui_mode = UiMode::Advanced;
                app.current_page = Page::Models;
            }
            ShotTarget::AdvancedVoice => {
                app.ui_mode = UiMode::Advanced;
                app.current_page = Page::Voice;
            }
        };

        let captured = ctx.input(|i| {
            i.events.iter().find_map(|ev| match ev {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(img) = captured
            && self.screenshot_pending
        {
            if let Some((_, name)) = SHOTS.get(self.screenshot_step) {
                let [w, h] = img.size;
                let mut rgba = Vec::with_capacity(w * h * 4);
                for px in &img.pixels {
                    rgba.extend_from_slice(&px.to_array());
                }
                if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                    let _ = buf.save(dir.join(name));
                }
            }
            self.screenshot_pending = false;
            self.screenshot_step += 1;
            self.screenshot_wait = 0;
            if let Some((next_t, _)) = SHOTS.get(self.screenshot_step) {
                apply_shot(self, *next_t);
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }

        if self.screenshot_step < SHOTS.len() && !self.screenshot_pending {
            if self.screenshot_wait == 0 {
                apply_shot(self, SHOTS[self.screenshot_step].0);
            }
            self.screenshot_wait += 1;
            if self.screenshot_wait >= 4 {
                self.screenshot_pending = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
        }
    }
    // ----------------------------------------------------------------
    // Left navigation rail (clean numbered wizard steps)
    // ----------------------------------------------------------------

    fn render_nav_rail(&mut self, ui: &mut Ui) {
        let r = self.readiness();
        let setup_done = r.drive_ok && r.engine_ok && r.runtime_ok;
        let voice_count = self
            .layout()
            .map(|l| installed_voice_models(l).len())
            .unwrap_or(0);
        let has_needle = self
            .layout()
            .map(|l| installed_voice_models(l).iter().any(|m| m.id == "needle3"))
            .unwrap_or(false);
        let models_done = r.models_ok;
        let home_ready = setup_done
            && (models_done || (self.drive_profile == DriveProfile::HomeAssistant && has_needle));

        egui::Panel::left("nav-rail")
            .resizable(false)
            .default_size(220.0)
            .frame(
                Frame::new()
                    .fill(BG_RAIL)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show_inside(ui, |ui| {
                // Brand header
                ui.horizontal(|ui| {
                    if let Some(tex) = &self.mascot {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::new(38.0, 38.0)));
                        ui.add_space(6.0);
                    }
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("USBuddy")
                                .size(18.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!("Installer · v{}", compiled_version()))
                                .size(11.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });

                ui.add_space(14.0);

                // Clean Guided | Advanced mode segmented switch
                let seg_w = ui.available_width();
                let btn_w = ((seg_w - 6.0) / 2.0).max(60.0);
                Frame::new()
                    .fill(BG_INPUT)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (mode, lbl) in
                                [(UiMode::Guided, "Guided"), (UiMode::Advanced, "Advanced")]
                            {
                                let active = self.ui_mode == mode;
                                let (fill, fg) = if active {
                                    (ACCENT_BG, ACCENT_LIGHT)
                                } else {
                                    (Color32::TRANSPARENT, TEXT_SECONDARY)
                                };
                                let btn = egui::Button::new(
                                    RichText::new(lbl).size(12.0).strong().color(fg),
                                )
                                .fill(fill)
                                .stroke(if active {
                                    Stroke::new(1.0_f32, ACCENT.linear_multiply(0.6))
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(btn_w - 4.0, 26.0));
                                if ui.add(btn).clicked() {
                                    self.ui_mode = mode;
                                    if self.current_page == Page::Settings {
                                        self.current_page = Page::Setup;
                                    }
                                }
                            }
                        });
                    });

                ui.add_space(14.0);

                if self.ui_mode == UiMode::Guided {
                    let in_settings = self.current_page == Page::Settings;
                    for step in WizardStep::ALL {
                        let done = match step {
                            WizardStep::Start => self.layout().is_some(),
                            WizardStep::Recipe => self.wizard_recipe.primary_llm_id.is_some(),
                            WizardStep::Install => home_ready,
                            WizardStep::Launch => home_ready,
                        };
                        let enabled = match step {
                            WizardStep::Start => true,
                            WizardStep::Recipe | WizardStep::Install => self.layout().is_some(),
                            WizardStep::Launch => setup_done || home_ready,
                        };
                        let selected = !in_settings && self.wizard_step == step;
                        if self.nav_custom_row(
                            ui,
                            Some(step.number()),
                            step.title(),
                            step.subtitle(),
                            Some(done),
                            enabled,
                            selected,
                        ) {
                            self.current_page = Page::Setup;
                            self.wizard_step = step;
                        }
                        ui.add_space(4.0);
                    }
                } else {
                    self.nav_step_row(ui, Page::Setup, Some(setup_done), true);
                    ui.add_space(4.0);
                    self.nav_step_row(ui, Page::Models, Some(models_done), r.drive_ok);
                    ui.add_space(4.0);
                    self.nav_step_row(ui, Page::Voice, Some(voice_count > 0), r.drive_ok);
                    ui.add_space(4.0);
                    self.nav_step_row(ui, Page::Home, Some(home_ready), setup_done);
                }

                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);

                self.nav_step_row(ui, Page::Settings, None, true);

                // Bottom system / target drive summary (compact fixed-height card pinned cleanly to bottom)
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    let box_w = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(box_w, 78.0),
                        Layout::top_down(Align::LEFT),
                        |ui| {
                            Frame::new()
                                .fill(BG_CARD)
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        let inner = (box_w - 22.0).max(120.0);
                                        ui.set_min_width(inner);
                                        ui.set_max_width(inner);
                                        let drive_label = self
                                            .layout()
                                            .and_then(|l| {
                                                l.root()
                                                    .file_name()
                                                    .and_then(|n| n.to_str())
                                                    .map(|s| s.to_string())
                                                    .or_else(|| Some(format_path(l.root())))
                                            })
                                            .or_else(|| {
                                                let t = self.drive.trim();
                                                (!t.is_empty()).then(|| {
                                                    std::path::Path::new(t)
                                                        .file_name()
                                                        .and_then(|n| n.to_str())
                                                        .map(|s| s.to_string())
                                                        .unwrap_or_else(|| t.to_string())
                                                })
                                            })
                                            .unwrap_or_else(|| "No drive selected".to_string());
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(drive_label)
                                                    .size(12.0)
                                                    .strong()
                                                    .color(if self.is_drive_disconnected() {
                                                        if self.drive_ejected_by_user {
                                                            TEXT_SECONDARY
                                                        } else {
                                                            DANGER
                                                        }
                                                    } else if r.drive_ok {
                                                        TEXT_PRIMARY
                                                    } else {
                                                        TEXT_MUTED
                                                    }),
                                            )
                                            .truncate(),
                                        );
                                        if self.is_drive_disconnected() {
                                            let (msg, col) = if self.drive_ejected_by_user {
                                                ("✓ Safely ejected", SUCCESS)
                                            } else {
                                                ("● Disconnected", DANGER)
                                            };
                                            ui.label(RichText::new(msg).size(10.5).color(col));
                                        } else if let Some(p) = &self.storage_profile {
                                            let avail = p
                                                .available_bytes
                                                .map(|b| format!("{} free", format_bytes(b)))
                                                .unwrap_or_default();
                                            let detail = if avail.is_empty() {
                                                p.kind.label().to_string()
                                            } else {
                                                format!("{} · {avail}", p.kind.label())
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(detail)
                                                        .size(10.5)
                                                        .color(TEXT_SECONDARY),
                                                )
                                                .truncate(),
                                            );
                                        }
                                        ui.label(
                                            RichText::new(format!(
                                                "Host: {:.1} GiB RAM free",
                                                self.memory.available_bytes as f64
                                                    / 1_073_741_824.0
                                            ))
                                            .size(10.5)
                                            .color(TEXT_MUTED),
                                        );
                                    });
                                });
                        },
                    );
                });
            });
    }

    fn nav_step_row(&mut self, ui: &mut Ui, page: Page, done: Option<bool>, enabled: bool) {
        let selected = self.current_page == page
            && (self.ui_mode == UiMode::Advanced || page == Page::Settings);
        if self.nav_custom_row(
            ui,
            page.step_number(),
            page.title(),
            page.nav_subtitle(),
            done,
            enabled,
            selected,
        ) {
            self.current_page = page;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn nav_custom_row(
        &self,
        ui: &mut Ui,
        step_num: Option<&str>,
        title: &str,
        subtitle: &str,
        done: Option<bool>,
        enabled: bool,
        selected: bool,
    ) -> bool {
        let height = 46.0;
        let sense = if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), sense);
        let painter = ui.painter();

        let bg = if selected {
            ACCENT_BG
        } else if enabled && resp.hovered() {
            BG_ROW
        } else {
            Color32::TRANSPARENT
        };
        painter.rect_filled(rect, CornerRadius::same(9), bg);
        if selected {
            painter.rect_stroke(
                rect,
                CornerRadius::same(9),
                Stroke::new(1.0_f32, ACCENT.linear_multiply(0.55)),
                egui::StrokeKind::Inside,
            );
        }

        let circle_center = rect.left_center() + Vec2::new(20.0, 0.0);
        let radius = 11.0;
        if let Some(num) = step_num {
            let is_done = done == Some(true);
            let (circle_fill, circle_stroke, glyph, glyph_color) = if !enabled {
                (
                    Color32::TRANSPARENT,
                    Stroke::new(1.0_f32, BORDER),
                    num,
                    TEXT_MUTED,
                )
            } else if is_done {
                (SUCCESS_BG, Stroke::new(1.2_f32, SUCCESS), "✓", SUCCESS)
            } else if selected {
                (ACCENT, Stroke::NONE, num, Color32::WHITE)
            } else {
                (
                    Color32::TRANSPARENT,
                    Stroke::new(1.2_f32, BORDER_STRONG),
                    num,
                    TEXT_SECONDARY,
                )
            };
            painter.circle(circle_center, radius, circle_fill, circle_stroke);
            painter.text(
                circle_center,
                egui::Align2::CENTER_CENTER,
                glyph,
                egui::FontId::proportional(11.5),
                glyph_color,
            );
        } else {
            let dot_color = if selected { ACCENT_LIGHT } else { TEXT_MUTED };
            painter.circle_stroke(circle_center, 5.5, Stroke::new(1.5_f32, dot_color));
        }

        let title_color = if !enabled {
            TEXT_MUTED
        } else if selected {
            TEXT_PRIMARY
        } else {
            Color32::from_rgb(0xCB, 0xD5, 0xE1)
        };
        let sub_color = if !enabled {
            Color32::from_rgb(0x47, 0x55, 0x69)
        } else {
            TEXT_MUTED
        };

        painter.text(
            rect.left_top() + Vec2::new(40.0, 8.0),
            egui::Align2::LEFT_TOP,
            title,
            egui::FontId::proportional(13.5),
            title_color,
        );
        painter.text(
            rect.left_top() + Vec2::new(40.0, 26.0),
            egui::Align2::LEFT_TOP,
            subtitle,
            egui::FontId::proportional(10.5),
            sub_color,
        );

        if !enabled {
            resp.on_hover_text("Complete the previous step first.");
            return false;
        }
        resp.clicked()
    }

    // ----------------------------------------------------------------
    // Bottom status bar + collapsible activity log drawer
    // ----------------------------------------------------------------

    fn render_bottom_bar_and_log(&mut self, ui: &mut Ui) {
        let queue_items = self.queue.snapshot();
        let active_dl = queue_items
            .iter()
            .filter(|i| matches!(i.status, QueueStatus::Running | QueueStatus::Pending))
            .count();

        if self.log_open {
            egui::Panel::bottom("log-drawer")
                .resizable(true)
                .default_size(190.0)
                .min_size(110.0)
                .frame(
                    Frame::new()
                        .fill(BG_INPUT)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .inner_margin(Margin::symmetric(16, 10)),
                )
                .show_inside(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Activity Log")
                                .size(12.5)
                                .strong()
                                .color(TEXT_SECONDARY),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Hide ▾").clicked() {
                                self.log_open = false;
                            }
                            if ui.small_button("Clear").clicked() {
                                self.output.clear();
                            }
                        });
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.output {
                                let color = if line.starts_with("[error]") || line.starts_with('✗')
                                {
                                    DANGER
                                } else if line.starts_with("[warn]") {
                                    WARNING
                                } else if line.starts_with('✓') {
                                    SUCCESS
                                } else {
                                    TEXT_SECONDARY
                                };
                                ui.label(RichText::new(line).monospace().size(11.5).color(color));
                            }
                        });
                });
        } else {
            egui::Panel::bottom("status-strip")
                .resizable(false)
                .exact_size(34.0)
                .frame(
                    Frame::new()
                        .fill(BG_RAIL)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .inner_margin(Margin::symmetric(16, 5)),
                )
                .show_inside(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        let (dot_color, status_text) = if self.is_drive_disconnected() {
                            if self.drive_ejected_by_user {
                                (SUCCESS, "Drive ejected")
                            } else {
                                (DANGER, "Drive disconnected")
                            }
                        } else if self.job_running {
                            (WARNING, "Working…")
                        } else if active_dl > 0 {
                            (ACCENT_LIGHT, "Downloading…")
                        } else {
                            (SUCCESS, "Ready")
                        };
                        ui.colored_label(dot_color, "●");
                        ui.label(
                            RichText::new(status_text)
                                .size(11.5)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );

                        if let Some(last) = self.output.last() {
                            ui.label(RichText::new("·").color(TEXT_MUTED));
                            let msg_w = (ui.available_width() - 250.0).max(80.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(msg_w, 20.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(last).size(11.5).color(TEXT_SECONDARY),
                                        )
                                        .truncate(),
                                    );
                                },
                            );
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let toggle_label = format!("Log ({}) ▴", self.output.len());
                            if ui.small_button(toggle_label).clicked() {
                                self.log_open = true;
                            }
                            if active_dl > 0 {
                                let dl_txt = if active_dl == 1 {
                                    "1 download active".to_string()
                                } else {
                                    format!("{active_dl} downloads active")
                                };
                                if pill(ui, &dl_txt, ACCENT_LIGHT, ACCENT_BG).clicked() {
                                    self.current_page = Page::Models;
                                }
                            }
                        });
                    });
                });
        }
    }

    // ----------------------------------------------------------------
    // Central panel + Page router
    // ----------------------------------------------------------------

    fn render_main(&mut self, ui: &mut Ui) {
        // Zero outer margin on CentralPanel so the vertical ScrollArea and its
        // scrollbar sit cleanly flush at the true right edge of the window
        // (never floating mid-page with a drop-shadow cutting across content).
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_CANVAS).inner_margin(Margin::same(0)))
            .show_inside(ui, |ui| {
                let panel_w = ui.available_width();
                // 28px left + 28px right padding + 14px scrollbar gutter.
                let content_w = (panel_w - 70.0).clamp(260.0, 920.0);
                let in_settings = self.current_page == Page::Settings;
                let (title, subtitle) = if in_settings {
                    (
                        "Settings",
                        "Download concurrency, catalog source, and model license preferences.",
                    )
                } else if self.ui_mode == UiMode::Guided {
                    match self.wizard_step {
                        WizardStep::Start => (
                            "Guided Installer",
                            "Tell us what you're building and where it will run — we'll assemble the right recipe.",
                        ),
                        WizardStep::Recipe => (
                            "Your Recipe",
                            "Required parts are pre-selected for your hardware. Toggle optional add-ons and compare trade-offs.",
                        ),
                        WizardStep::Install => (
                            "Review & Install",
                            "Everything in your recipe ready to install onto your USB drive in one click.",
                        ),
                        WizardStep::Launch => (
                            "Launch",
                            "Review your stick and open the launcher when you're ready.",
                        ),
                    }
                } else {
                    match self.current_page {
                        Page::Setup => (
                            "Setup",
                            "Choose your USB drive, what it's for, and install the engine.",
                        ),
                        Page::Models => (
                            "Models",
                            "Pick a starter bundle or download individual AI models.",
                        ),
                        Page::Voice => (
                            "Voice & Audio",
                            "Optional local speech recognition, text-to-speech, and Home Assistant tool routing.",
                        ),
                        Page::Home => (
                            "Launch",
                            "Review your stick and open the launcher when you're ready.",
                        ),
                        Page::Settings => (
                            "Settings",
                            "Download concurrency, catalog source, and model license preferences.",
                        ),
                    }
                };

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        Frame::new()
                            .fill(Color32::TRANSPARENT)
                            .inner_margin(Margin::symmetric(28, 22))
                            .show(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.set_min_width(content_w);
                                    ui.set_max_width(content_w);

                                    // Page header
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(title)
                                                .size(22.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        if self.ui_mode == UiMode::Advanced
                                            && self.current_page == Page::Models
                                        {
                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if secondary_button(
                                                        ui,
                                                        !self.job_running,
                                                        "Refresh catalog",
                                                    )
                                                    .on_hover_text(
                                                        "Fetch latest catalog from network (falls back to bundled offline snapshot).",
                                                    )
                                                    .clicked()
                                                    {
                                                        self.action_refresh_catalog_network();
                                                    }
                                                    let n = self
                                                        .catalog
                                                        .as_ref()
                                                        .map(|c| c.models.len())
                                                        .unwrap_or(0);
                                                    ui.label(
                                                        RichText::new(format!(
                                                            "{n} models · {}",
                                                            self.catalog_source.label()
                                                        ))
                                                        .size(11.5)
                                                        .color(TEXT_MUTED),
                                                    );
                                                },
                                            );
                                        }
                                    });
                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(subtitle)
                                                .size(12.5)
                                                .color(TEXT_SECONDARY),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(18.0);

                                    self.render_drive_disconnected_banner(ui);

                                    if in_settings {
                                        self.render_page_settings(ui);
                                    } else if self.ui_mode == UiMode::Guided {
                                        match self.wizard_step {
                                            WizardStep::Start => self.render_wizard_start(ui),
                                            WizardStep::Recipe => self.render_wizard_recipe(ui),
                                            WizardStep::Install => self.render_wizard_install(ui),
                                            WizardStep::Launch => self.render_page_launch(ui),
                                        }
                                    } else {
                                        match self.current_page {
                                            Page::Setup => self.render_page_setup(ui),
                                            Page::Models => self.render_page_models(ui),
                                            Page::Voice => self.render_page_voice(ui),
                                            Page::Home => self.render_page_launch(ui),
                                            Page::Settings => self.render_page_settings(ui),
                                        }
                                    }
                                    ui.add_space(16.0);
                                });
                            });
                    });
            });
    }

    // ----------------------------------------------------------------
    // Step 1 · Setup
    // ----------------------------------------------------------------

    fn render_page_setup(&mut self, ui: &mut Ui) {
        self.render_update_banner(ui);
        self.render_drive_card(ui);
        ui.add_space(16.0);
        self.render_profile_card(ui);
        ui.add_space(16.0);
        self.render_engine_card(ui);

        let r = self.readiness();
        let can_continue = r.drive_ok;
        let (_, next) = wizard_footer(ui, None, Some(("Continue to Models →", can_continue)));
        if next {
            self.current_page = Page::Models;
        }
    }

    fn drive_update_available(&self) -> Option<(String, String)> {
        let current = self.layout()?.read_current().ok()?;
        let active = semver::Version::parse(&current.active).ok()?;
        let ours = semver::Version::parse(compiled_version()).ok()?;
        (ours > active).then(|| (current.active, compiled_version().to_string()))
    }

    pub(crate) fn render_update_banner(&mut self, ui: &mut Ui) {
        let Some((active, newer)) = self.drive_update_available() else {
            return;
        };
        let outer_w = ui.available_width().max(240.0);
        let inner_w = (outer_w - 34.0).max(200.0);
        Frame::new()
            .fill(WARNING_BG)
            .stroke(Stroke::new(1.0_f32, WARNING.linear_multiply(0.65)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("Drive update available: v{active} → v{newer}"))
                            .size(13.5)
                            .strong()
                            .color(TEXT_PRIMARY),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if primary_button(ui, !self.job_running, &format!("Update to v{newer}"))
                            .clicked()
                        {
                            self.action_install_runtime_host();
                        }
                    });
                });
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Stages the new runtime beside the old version and switches atomically.",
                        )
                        .size(12.0)
                        .color(TEXT_SECONDARY),
                    )
                    .wrap(),
                );
            });
        ui.add_space(16.0);
    }

    pub(crate) fn render_drive_disconnected_banner(&mut self, ui: &mut Ui) {
        if !self.is_drive_disconnected() {
            return;
        }
        let outer_w = ui.available_width().max(240.0);
        let inner_w = (outer_w - 34.0).max(200.0);
        let (fill, stroke_col, title, body) = if self.drive_ejected_by_user {
            (
                SUCCESS_BG,
                SUCCESS,
                "Drive safely ejected",
                format!(
                    "{} has been ejected. You can unplug it safely, reconnect it, or pick another drive.",
                    self.drive.trim()
                ),
            )
        } else {
            (
                DANGER_BG,
                DANGER,
                "Drive disconnected",
                format!(
                    "{} was unmounted or unplugged. Active downloads were canceled to prevent write errors. Reconnect the drive or pick another folder.",
                    self.drive.trim()
                ),
            )
        };
        Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, stroke_col.linear_multiply(0.75)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(title).size(13.5).strong().color(TEXT_PRIMARY));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(ui, true, "Pick another drive…").clicked() {
                                self.pick_drive();
                            }
                        });
                    });
                    ui.add(
                        egui::Label::new(RichText::new(body).size(12.0).color(TEXT_SECONDARY))
                            .wrap(),
                    );
                });
            });
        ui.add_space(16.0);
    }

    pub(crate) fn render_drive_card(&mut self, ui: &mut Ui) {
        let (badge_txt, badge_fg, badge_bg) = if self.is_drive_disconnected() {
            if self.drive_ejected_by_user {
                ("Ejected".to_string(), SUCCESS, SUCCESS_BG)
            } else {
                ("Disconnected".to_string(), DANGER, DANGER_BG)
            }
        } else if !self.drive.trim().is_empty() && !self.drive_present {
            ("Path not found".to_string(), DANGER, DANGER_BG)
        } else {
            match self.layout() {
                None => ("Not selected".to_string(), TEXT_MUTED, BG_ROW),
                Some(l) if !l.is_initialized() => ("Needs setup".to_string(), WARNING, WARNING_BG),
                Some(l) => match l.read_current() {
                    Ok(c) => (format!("Ready · v{}", c.active), SUCCESS, SUCCESS_BG),
                    Err(_) => ("Needs repair".to_string(), DANGER, DANGER_BG),
                },
            }
        };

        section_card(
            ui,
            "Target Drive",
            Some("Pick the USB drive or folder where USBuddy will live."),
            |ui| {
                pill(ui, &badge_txt, badge_fg, badge_bg);
            },
            |ui| {
                // Path input + Browse button
                ui.horizontal(|ui| {
                    let input_w = (ui.available_width() - 130.0).max(160.0);
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.drive)
                            .hint_text("/Volumes/USBUDDY")
                            .margin(Margin::symmetric(10, 7))
                            .desired_width(input_w),
                    );
                    if resp.changed() {
                        self.refresh_layout();
                        self.refresh_engine_status();
                    }
                    if secondary_button(ui, true, "Browse…").clicked() {
                        self.pick_drive();
                    }
                });

                ui.add_space(10.0);

                let initialized = self.layout().is_some_and(|l| l.is_initialized());
                let active_ver = self
                    .layout()
                    .and_then(|l| l.read_current().ok())
                    .map(|c| c.active);
                let target_ver = compiled_version();
                let needs_update = initialized && active_ver.as_deref() != Some(target_ver);

                ui.horizontal_wrapped(|ui| {
                    let has_drive = self.layout().is_some();
                    if !initialized {
                        if primary_button(ui, has_drive, "Initialise Drive")
                            .on_hover_text(
                                "Creates the portable USBuddy directory structure, launchers, and installs the local runtime.",
                            )
                            .clicked()
                        {
                            self.action_init();
                        }
                    } else if needs_update {
                        if primary_button(ui, true, &format!("Update Drive to v{target_ver}"))
                            .clicked()
                        {
                            self.action_init();
                        }
                    } else if secondary_button(ui, true, "Refresh Runtime")
                        .on_hover_text("Re-copies the local runtime and refreshes launcher scripts.")
                        .clicked()
                    {
                        self.action_init();
                    }

                    // Quiet detected storage badge right alongside
                    if let Some(p) = &self.storage_profile {
                        ui.add_space(4.0);
                        pill(ui, &p.summary_badge(), TEXT_SECONDARY, BG_ROW)
                            .on_hover_text(&p.reason);
                    } else if self.storage_probe_rx.is_some() {
                        ui.label(
                            RichText::new("Detecting drive speed…")
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    }
                });

                ui.add_space(6.0);
                ui.collapsing("Version & rollback options", |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if !initialized {
                            ui.label(RichText::new("Init version:").size(12.0).color(TEXT_SECONDARY));
                            ui.add(
                                egui::TextEdit::singleline(&mut self.init_version)
                                    .desired_width(80.0),
                            );
                        }
                        if secondary_button(ui, initialized, "Rollback to previous version")
                            .on_hover_text(
                                "Atomically switches current.json back to the previously installed runtime version.",
                            )
                            .clicked()
                        {
                            self.action_rollback();
                        }
                    });
                });
            },
        );
    }

    fn render_profile_card(&mut self, ui: &mut Ui) {
        section_card(
            ui,
            "What is this stick for?",
            Some("Sets smart defaults for models, voice tools, and target platform."),
            |_| {},
            |ui| {
                let avail = ui.available_width();
                let cols = if avail >= 520.0 { 2 } else { 1 };
                let gap = 12.0;
                // Each tile has 28px horizontal margin (14 left + 14 right) + 3px border safety.
                let tile_w = if cols == 2 {
                    ((avail - gap) / 2.0 - 30.0).max(180.0)
                } else {
                    (avail - 30.0).max(180.0)
                };

                let mut picked_prof: Option<DriveProfile> = None;
                for (row_idx, row) in DriveProfile::ALL.chunks(cols).enumerate() {
                    if row_idx > 0 {
                        ui.add_space(10.0);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for &prof in row {
                            let selected = self.drive_profile == prof;
                            let exp_badge = prof.is_experimental().then_some("Experimental");
                            let tile_title = match prof {
                                DriveProfile::ChatOnTheGo => "Chat on the Go",
                                DriveProfile::HomeAssistant => "Home Assistant",
                                DriveProfile::MimirMeetings => "USBuddy × Mimir",
                                DriveProfile::AllInOne => "All-in-One",
                            };
                            let resp = selectable_tile(
                                ui,
                                ("mode-tile", prof.id()),
                                tile_w,
                                selected,
                                tile_title,
                                exp_badge,
                                prof.summary(),
                            );
                            if resp.clicked() {
                                picked_prof = Some(prof);
                            }
                        }
                    });
                }

                if let Some(prof) = picked_prof {
                    self.drive_profile = prof;
                    self.selected_preset_id = None;
                    match prof {
                        DriveProfile::HomeAssistant => {
                            self.voice_target =
                                VoiceTargetChoice::Single(EngineTarget::LINUX_ARM64);
                            self.ram_preview = RamPreviewTarget::Pi4_4Gb;
                            self.model_category = ModelCategoryFilter::FitsTarget;
                        }
                        DriveProfile::ChatOnTheGo | DriveProfile::MimirMeetings => {
                            self.ram_preview = RamPreviewTarget::ThisHost;
                            self.model_category = ModelCategoryFilter::All;
                            self.voice_target = VoiceTargetChoice::Single(
                                EngineTarget::current_host().unwrap_or(EngineTarget::MACOS_ARM64),
                            );
                        }
                        DriveProfile::AllInOne => {
                            self.ram_preview = RamPreviewTarget::ThisHost;
                            self.model_category = ModelCategoryFilter::All;
                            self.voice_target = VoiceTargetChoice::AllPlatforms;
                        }
                    }
                    if let Some(layout) = self.layout().cloned() {
                        match DriveProfileConfig::for_profile(prof).save(&layout) {
                            Ok(()) => self.log(format!("✓ Mode set to {}", prof.label())),
                            Err(e) => {
                                self.log(format!("[error] could not save drive profile: {e}"))
                            }
                        }
                    }
                }
            },
        );
    }

    fn render_engine_card(&mut self, ui: &mut Ui) {
        let host = EngineTarget::current_host();
        let installed_count = self.engines.iter().filter(|s| s.installed).count();
        let total_platforms = self.engines.len().max(EngineTarget::ALL.len());
        let host_installed = host
            .and_then(|h| self.engines.iter().find(|s| s.target == h))
            .map(|s| s.installed)
            .unwrap_or(false);
        let all_installed = !self.engines.is_empty() && installed_count == self.engines.len();

        let (badge_txt, badge_fg, badge_bg) = if self.layout().is_none() {
            ("Pick a drive first".to_string(), TEXT_MUTED, BG_ROW)
        } else if all_installed {
            ("Portable · 6/6".to_string(), SUCCESS, SUCCESS_BG)
        } else if host_installed {
            (
                format!("Ready for this machine ({installed_count}/{total_platforms})"),
                SUCCESS,
                SUCCESS_BG,
            )
        } else {
            ("Not installed".to_string(), WARNING, WARNING_BG)
        };

        section_card(
            ui,
            "Engine & Runtime",
            Some("Installs llama.cpp and the portable USBuddy runtime onto your drive."),
            |ui| {
                pill(ui, &badge_txt, badge_fg, badge_bg);
            },
            |ui| {
                let initialized = self.layout().is_some_and(|l| l.is_initialized());
                if !initialized {
                    ui.label(
                        RichText::new("Initialise the target drive above to install the engine.")
                            .size(12.5)
                            .color(TEXT_MUTED),
                    );
                    return;
                }

                // Inline determinate progress bar when an engine/runtime job is running
                self.render_inline_engine_progress(ui);

                let busy = self.job_running;
                ui.horizontal_wrapped(|ui| {
                    if primary_button(ui, !busy && host.is_some(), "Install for this machine")
                        .on_hover_text(
                            "Downloads llama.cpp for this computer and copies the local USBuddy runtime onto the drive.",
                        )
                        .clicked()
                    {
                        self.action_install_runtime_host();
                        self.action_install_engine(EngineSelection::CurrentHost);
                        self.refresh_engine_status();
                    }
                    if secondary_button(ui, !busy, "Make portable (all 6 platforms)")
                        .on_hover_text(
                            "Installs llama.cpp and runtimes for macOS, Linux (x64 & Raspberry Pi ARM64), and Windows so the stick boots on any machine.",
                        )
                        .clicked()
                    {
                        self.action_setup_portable();
                    }
                });

                ui.add_space(8.0);
                let disclosure_title = format!(
                    "Platform breakdown ({installed_count}/{total_platforms} installed) & manual controls"
                );
                ui.collapsing(disclosure_title, |ui| {
                    let host_dir = host.map(|h| h.dir_name());
                    ui.horizontal_wrapped(|ui| {
                        for st in &self.engines {
                            let is_host = host_dir.as_deref() == Some(&st.target.dir_name());
                            let name = if is_host {
                                format!("{} (this host)", st.target.dir_name())
                            } else {
                                st.target.dir_name()
                            };
                            if st.installed {
                                pill(ui, &format!("✓ {name}"), SUCCESS, SUCCESS_BG);
                            } else {
                                pill(ui, &name, TEXT_MUTED, BG_ROW);
                            }
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        if row_action_button(
                            ui,
                            !busy && host.is_some(),
                            false,
                            "Engine: this host",
                        )
                        .clicked()
                        {
                            self.action_install_engine(EngineSelection::CurrentHost);
                        }
                        if row_action_button(ui, !busy, false, "Engine: all platforms").clicked() {
                            self.action_install_engine(EngineSelection::AllPlatforms);
                        }
                        if row_action_button(ui, !busy, false, "Runtime: copy local").clicked() {
                            self.action_install_runtime_host();
                            self.refresh_engine_status();
                        }
                        if row_action_button(ui, !busy, false, "Runtime: fetch all releases")
                            .clicked()
                        {
                            self.action_install_runtimes_from_release(
                                EngineSelection::AllPlatforms,
                            );
                        }
                    });
                });
            },
        );
    }

    pub(crate) fn render_inline_engine_progress(&self, ui: &mut Ui) {
        let snapshot = self.engine_progress.lock().unwrap().clone();
        let Some(prog) = snapshot else {
            return;
        };
        list_row(ui, true, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(&prog.label)
                        .size(12.5)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if prog.asset_total > 0 {
                        ui.label(
                            RichText::new(format!("{}/{}", prog.asset_idx, prog.asset_total))
                                .size(11.5)
                                .color(ACCENT_LIGHT),
                        );
                    }
                });
            });
            if !prog.current_asset.is_empty() {
                ui.label(
                    RichText::new(&prog.current_asset)
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
            }
            ui.add_space(4.0);
            let bar = match prog.percent() {
                Some(p) => egui::ProgressBar::new(p).show_percentage().animate(true),
                None => egui::ProgressBar::new(0.0).text("Working…").animate(true),
            };
            ui.add(bar.desired_width(ui.available_width()).desired_height(14.0));
            if prog.bytes_done > 0 {
                let bytes_txt = match prog.bytes_total {
                    Some(t) => format!("{} / {}", format_bytes(prog.bytes_done), format_bytes(t)),
                    None => format_bytes(prog.bytes_done),
                };
                ui.label(RichText::new(bytes_txt).size(11.0).color(TEXT_MUTED));
            }
        });
        ui.add_space(10.0);
    }

    // ----------------------------------------------------------------
    // Step 2 · Models
    // ----------------------------------------------------------------

    fn render_page_models(&mut self, ui: &mut Ui) {
        self.render_queue_card(ui);
        self.render_models_section(ui);

        let (back, next) = wizard_footer(
            ui,
            Some("← Back to Setup"),
            Some(("Continue to Voice →", true)),
        );
        if back {
            self.current_page = Page::Setup;
        }
        if next {
            self.current_page = Page::Voice;
        }
    }

    pub(crate) fn render_queue_card(&mut self, ui: &mut Ui) {
        let items = self.queue.snapshot();
        if items.is_empty() {
            return;
        }
        let active_count = items
            .iter()
            .filter(|i| matches!(i.status, QueueStatus::Running | QueueStatus::Pending))
            .count();
        let title = if active_count > 0 {
            format!("Downloads ({active_count} active)")
        } else {
            format!("Downloads ({} complete)", items.len())
        };

        let streams = self.queue.max_concurrent();
        let stream_txt = if streams == 1 {
            "1 stream".to_string()
        } else {
            format!("{streams} parallel")
        };
        let storage_badge = match &self.storage_profile {
            Some(p) => format!("{stream_txt} · {}", p.summary_badge()),
            None => stream_txt,
        };
        let storage_tip = self
            .storage_profile
            .as_ref()
            .map(|p| p.reason.clone())
            .unwrap_or_else(|| "Concurrency adapts automatically to drive speed.".to_string());

        let mut to_cancel: Option<u64> = None;
        let mut clear_finished = false;

        section_card(
            ui,
            &title,
            None,
            |ui| {
                if row_action_button(ui, true, false, "Clear done").clicked() {
                    clear_finished = true;
                }
                pill(ui, &storage_badge, TEXT_SECONDARY, BG_ROW).on_hover_text(&storage_tip);
            },
            |ui| {
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    let is_running = matches!(item.status, QueueStatus::Running);
                    list_row(ui, is_running, |ui| {
                        ui.horizontal(|ui| {
                            let (badge, fg, bg) = match &item.status {
                                QueueStatus::Pending => ("Queued", TEXT_SECONDARY, BG_CARD),
                                QueueStatus::Running => ("Downloading", ACCENT_LIGHT, ACCENT_BG),
                                QueueStatus::Done => ("Done", SUCCESS, SUCCESS_BG),
                                QueueStatus::Canceled => ("Canceled", TEXT_MUTED, BG_CARD),
                                QueueStatus::Failed(_) => ("Failed", DANGER, DANGER_BG),
                            };
                            pill(ui, badge, fg, bg);
                            ui.label(
                                RichText::new(&item.label)
                                    .size(12.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if matches!(
                                    item.status,
                                    QueueStatus::Pending | QueueStatus::Running
                                ) && ghost_remove_button(ui, true, "Cancel download").clicked()
                                {
                                    to_cancel = Some(item.id);
                                }
                            });
                        });
                        if matches!(item.status, QueueStatus::Running | QueueStatus::Pending) {
                            ui.add_space(5.0);
                            let bar = match item.percent() {
                                Some(p) => egui::ProgressBar::new(p).show_percentage(),
                                None if is_running => {
                                    egui::ProgressBar::new(0.0).text("starting…").animate(true)
                                }
                                None => egui::ProgressBar::new(0.0),
                            };
                            ui.add(bar.desired_width(ui.available_width()).desired_height(14.0));
                        }
                        let detail = format_queue_detail(item);
                        ui.label(RichText::new(detail).size(11.5).color(
                            if matches!(item.status, QueueStatus::Failed(_)) {
                                DANGER
                            } else {
                                TEXT_SECONDARY
                            },
                        ));
                    });
                }
            },
        );
        ui.add_space(16.0);

        if let Some(id) = to_cancel {
            self.action_cancel_queue_item(id);
        }
        if clear_finished {
            self.action_clear_finished_queue();
        }
    }

    fn render_models_section(&mut self, ui: &mut Ui) {
        let Some(catalog) = self.catalog.clone() else {
            section_card(
                ui,
                "Model Catalog",
                Some("No catalog loaded yet."),
                |_| {},
                |ui| {
                    if primary_button(ui, true, "Load Bundled Catalog").clicked() {
                        self.load_bundled_catalog_in_memory();
                    }
                },
            );
            return;
        };

        let installed_files: Vec<String> = self
            .layout()
            .map(|l| {
                std::fs::read_dir(l.models_dir())
                    .map(|rd| {
                        rd.filter_map(|e| e.ok())
                            .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();

        let queued_items: Vec<QueueItem> = self
            .queue
            .snapshot()
            .into_iter()
            .filter(|i| matches!(i.status, QueueStatus::Pending | QueueStatus::Running))
            .collect();

        let mut to_download: Option<ModelEntry> = None;
        let mut to_download_preset: Vec<ModelEntry> = Vec::new();
        let mut to_remove: Option<String> = None;
        let mut to_cancel_queue: Option<u64> = None;

        // 1. Clean single-card Starter Bundle bar (replaces 5 sprawling buttons)
        let presets = catalog.stick_presets();
        let default_preset_id = match self.drive_profile {
            DriveProfile::HomeAssistant => "pi4-ha-8gb",
            DriveProfile::MimirMeetings => "mimir-notes-16gb",
            DriveProfile::ChatOnTheGo => "pocket-16gb",
            DriveProfile::AllInOne => "coder-64gb",
        };
        if !presets.is_empty() {
            let active_id = self
                .selected_preset_id
                .as_deref()
                .unwrap_or(default_preset_id);
            let active_preset = presets
                .iter()
                .find(|p| p.id == active_id)
                .unwrap_or(&presets[0]);
            let is_recommended = active_preset.id == default_preset_id;

            let missing: Vec<ModelEntry> = active_preset
                .model_ids
                .iter()
                .filter_map(|id| catalog.models.iter().find(|m| m.id == *id))
                .filter(|m| {
                    !installed_files.contains(&m.file_name)
                        && !queued_items.iter().any(|q| q.file_name == m.file_name)
                })
                .cloned()
                .collect();

            let drive_ok = self.layout().is_some();
            let mut picked_preset: Option<String> = None;

            section_card(
                ui,
                "Starter Bundle",
                Some("One-click curated bundle sized for your setup mode."),
                |ui| {
                    egui::ComboBox::from_id_salt("bundle-picker")
                        .selected_text(&active_preset.name)
                        .width(230.0)
                        .show_ui(ui, |ui| {
                            for p in &presets {
                                let label = if p.id == default_preset_id {
                                    format!("{} (Recommended)", p.name)
                                } else {
                                    p.name.clone()
                                };
                                if ui
                                    .selectable_label(active_preset.id == p.id, label)
                                    .clicked()
                                {
                                    picked_preset = Some(p.id.clone());
                                }
                            }
                        });
                },
                |ui| {
                    list_row(ui, is_recommended, |ui| {
                        ui.horizontal(|ui| {
                            let left_w = (ui.available_width() - 190.0).max(160.0);
                            ui.vertical(|ui| {
                                ui.set_min_width(left_w);
                                ui.set_max_width(left_w);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new(&active_preset.name)
                                            .size(13.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    );
                                    if is_recommended {
                                        pill(ui, "Recommended", ACCENT_LIGHT, ACCENT_BG);
                                    }
                                });
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&active_preset.description)
                                            .size(12.0)
                                            .color(TEXT_SECONDARY),
                                    )
                                    .wrap(),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} model(s) · {} total · {} GB+ drive",
                                        active_preset.model_ids.len(),
                                        format_bytes(active_preset.total_size_bytes),
                                        active_preset.recommended_drive_gb
                                    ))
                                    .size(11.0)
                                    .color(TEXT_MUTED),
                                );
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if missing.is_empty() {
                                    pill(ui, "✓ Installed", SUCCESS, SUCCESS_BG);
                                } else {
                                    let btn_lbl = format!(
                                        "Download ({})",
                                        format_bytes(missing.iter().map(|m| m.size_bytes).sum())
                                    );
                                    if primary_button(ui, drive_ok, &btn_lbl)
                                        .on_disabled_hover_text("Pick a drive on Step 1 first.")
                                        .clicked()
                                    {
                                        to_download_preset = missing;
                                    }
                                }
                            });
                        });
                    });
                },
            );
            if let Some(pid) = picked_preset {
                self.selected_preset_id = Some(pid);
            }
            ui.add_space(16.0);
        }

        // 2. Main Catalog Browser (clean controls + scannable row cards)
        let effective_mem = self.ram_preview.effective_memory(self.memory);
        let query = self.model_search.trim().to_ascii_lowercase();

        let filtered: Vec<&ModelEntry> = catalog
            .models
            .iter()
            .filter(|m| {
                self.model_category.matches(m, effective_mem)
                    && (query.is_empty()
                        || m.display_name.to_ascii_lowercase().contains(&query)
                        || m.id.to_ascii_lowercase().contains(&query)
                        || m.aliases
                            .iter()
                            .any(|a| a.to_ascii_lowercase().contains(&query)))
            })
            .collect();

        section_card(
            ui,
            "All Models",
            None,
            |ui| {
                ui.label(
                    RichText::new(format!(
                        "Showing {} of {}",
                        filtered.len(),
                        catalog.models.len()
                    ))
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
            },
            |ui| {
                // Row 1: Search + Target RAM preview dropdown
                ui.horizontal(|ui| {
                    let search_w = (ui.available_width() - 310.0).clamp(160.0, 280.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.model_search)
                            .hint_text("Search models (qwen, gemma, kimi, laya)…")
                            .margin(Margin::symmetric(10, 6))
                            .desired_width(search_w),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("ram-preview-combo")
                            .selected_text(self.ram_preview.label())
                            .width(195.0)
                            .show_ui(ui, |ui| {
                                for rt in RamPreviewTarget::ALL {
                                    if ui
                                        .selectable_label(self.ram_preview == rt, rt.label())
                                        .clicked()
                                    {
                                        self.ram_preview = rt;
                                    }
                                }
                            });
                        ui.label(
                            RichText::new("Check fit for:")
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                    });
                });

                ui.add_space(8.0);

                // Row 2: Clean pill filter chips
                ui.horizontal_wrapped(|ui| {
                    for cat in ModelCategoryFilter::ALL {
                        if filter_chip(ui, cat.label(), self.model_category == cat).clicked() {
                            self.model_category = cat;
                        }
                    }
                });

                ui.add_space(12.0);

                if filtered.is_empty() {
                    ui.label(
                        RichText::new("No models match your current filter.")
                            .size(13.0)
                            .color(TEXT_MUTED),
                    );
                }

                for (idx, model) in filtered.iter().enumerate() {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    let installed = installed_files.contains(&model.file_name);
                    let queue_entry = queued_items.iter().find(|i| i.file_name == model.file_name);
                    let total_size =
                        model.size_bytes + model.mmproj.as_ref().map_or(0, |mp| mp.size_bytes);
                    let decision = preview_model_fit(model, effective_mem);

                    list_row(ui, false, |ui| {
                        ui.horizontal(|ui| {
                            // Left: Model name + structured capability micro-chips
                            let left_w = (ui.available_width() - 280.0).max(160.0);
                            ui.vertical(|ui| {
                                ui.set_min_width(left_w);
                                ui.set_max_width(left_w);
                                let mmproj_note = model
                                    .mmproj
                                    .as_ref()
                                    .map(|mp| {
                                        format!(
                                            "\nSidecar: {} ({})",
                                            mp.file_name,
                                            format_bytes(mp.size_bytes)
                                        )
                                    })
                                    .unwrap_or_default();
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(&model.display_name)
                                            .size(13.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(format!(
                                    "ID: {}\nFile: {}\nLicense: {}\nCapabilities: {}{}",
                                    model.id,
                                    model.file_name,
                                    model.license.spdx,
                                    model.capabilities.join(", "),
                                    mmproj_note,
                                ));

                                ui.add_space(3.0);
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let mut shown_any = false;
                                    if model.profile != "aligned" {
                                        let prof_col = if model.profile == "code" {
                                            ACCENT_LIGHT
                                        } else {
                                            WARNING
                                        };
                                        micro_chip(ui, &model.profile, prof_col);
                                        shown_any = true;
                                    }
                                    if model.capabilities.iter().any(|c| c == "systemone") {
                                        micro_chip(ui, "system-1", PURPLE);
                                        shown_any = true;
                                    }
                                    if model.mmproj.is_some()
                                        || model.capabilities.iter().any(|c| c == "vision")
                                    {
                                        micro_chip(ui, "vision", ACCENT_LIGHT);
                                        shown_any = true;
                                    }
                                    if model.capabilities.iter().any(|c| c == "audio") {
                                        micro_chip(ui, "audio", SUCCESS);
                                        shown_any = true;
                                    }
                                    if model.capabilities.iter().any(|c| c == "reasoning") {
                                        micro_chip(ui, "reasoning", TEXT_SECONDARY);
                                        shown_any = true;
                                    }
                                    if model.capabilities.iter().any(|c| c == "code")
                                        && model.profile != "code"
                                    {
                                        micro_chip(ui, "code", ACCENT_LIGHT);
                                        shown_any = true;
                                    }
                                    if model.auth.is_some() {
                                        micro_chip(ui, "HF token", WARNING);
                                        shown_any = true;
                                    }
                                    if !shown_any {
                                        if model
                                            .capabilities
                                            .iter()
                                            .any(|c| c == "function_calling")
                                        {
                                            micro_chip(ui, "chat · tools", TEXT_SECONDARY);
                                        } else {
                                            micro_chip(ui, "chat", TEXT_SECONDARY);
                                        }
                                    }
                                });
                            });

                            // Right: Action + Fit pill + Size (right-to-left keeps columns aligned)
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                // Fixed-width Action area
                                ui.allocate_ui_with_layout(
                                    Vec2::new(112.0, 28.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if installed {
                                            if ghost_remove_button(ui, true, "Remove from drive")
                                                .clicked()
                                            {
                                                to_remove = Some(model.file_name.clone());
                                            }
                                            pill(ui, "Installed", SUCCESS, SUCCESS_BG);
                                        } else if let Some(q) = queue_entry {
                                            if ghost_remove_button(ui, true, "Cancel").clicked() {
                                                to_cancel_queue = Some(q.id);
                                            }
                                            let txt = match &q.status {
                                                QueueStatus::Pending => "Queued".to_string(),
                                                QueueStatus::Running => match q.percent() {
                                                    Some(p) => format!("{:.0}%", p * 100.0),
                                                    None => "Starting…".to_string(),
                                                },
                                                _ => String::new(),
                                            };
                                            pill(ui, &txt, ACCENT_LIGHT, ACCENT_BG);
                                        } else {
                                            let enabled = self.layout().is_some();
                                            if row_action_button(ui, enabled, true, "Download")
                                                .on_disabled_hover_text(
                                                    "Pick a drive on Step 1 first.",
                                                )
                                                .clicked()
                                            {
                                                to_download = Some((*model).clone());
                                            }
                                        }
                                    },
                                );

                                // Fixed-width Fit pill
                                ui.allocate_ui_with_layout(
                                    Vec2::new(72.0, 24.0),
                                    Layout::centered_and_justified(egui::Direction::LeftToRight),
                                    |ui| {
                                        let (txt, fg, bg) = match decision.band {
                                            FitBand::Green => ("Fits", SUCCESS, SUCCESS_BG),
                                            FitBand::Yellow => ("Tight", WARNING, WARNING_BG),
                                            FitBand::Red => ("Too big", DANGER, DANGER_BG),
                                        };
                                        let headroom = if decision.remaining_bytes >= 0 {
                                            format!(
                                                "{} headroom",
                                                format_bytes(decision.remaining_bytes as u64)
                                            )
                                        } else {
                                            format!(
                                                "{} over available RAM",
                                                format_bytes((-decision.remaining_bytes) as u64)
                                            )
                                        };
                                        pill(ui, txt, fg, bg).on_hover_text(format!(
                                            "Est. {} required / {} available ({})\nTarget: {}",
                                            format_bytes(decision.required_bytes),
                                            format_bytes(effective_mem.available_bytes),
                                            headroom,
                                            self.ram_preview.label()
                                        ));
                                    },
                                );

                                // Fixed-width Size
                                ui.allocate_ui_with_layout(
                                    Vec2::new(72.0, 24.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format_bytes(total_size))
                                                .size(12.0)
                                                .color(TEXT_SECONDARY),
                                        );
                                    },
                                );
                            });
                        });
                    });
                }
            },
        );

        if let Some(entry) = to_download {
            self.action_download(entry);
        }
        for entry in to_download_preset {
            self.action_download(entry);
        }
        if let Some(file_name) = to_remove {
            self.action_remove(&file_name);
        }
        if let Some(id) = to_cancel_queue {
            self.action_cancel_queue_item(id);
        }
    }

    // ----------------------------------------------------------------
    // Step 3 · Voice
    // ----------------------------------------------------------------

    pub(crate) fn spawn_voice_job<F>(&mut self, label: &str, work: F)
    where
        F: FnOnce(std::sync::mpsc::Sender<Job>, Arc<std::sync::Mutex<Option<EngineJobProgress>>>)
            + Send
            + 'static,
    {
        if self.job_running {
            self.log("[busy] previous job still running");
            return;
        }
        let prog = self.engine_progress.clone();
        *prog.lock().unwrap() = Some(EngineJobProgress {
            label: label.to_string(),
            ..Default::default()
        });
        let label_owned = label.to_string();
        self.spawn_blocking(&label_owned, move |tx| {
            work(tx, prog.clone());
            *prog.lock().unwrap() = None;
        });
    }

    fn render_page_voice(&mut self, ui: &mut Ui) {
        let Some(layout) = self.layout().cloned() else {
            section_card(
                ui,
                "Voice & Audio",
                Some("Select and initialise a USB drive on Step 1 first."),
                |_| {},
                |ui| {
                    if primary_button(ui, true, "Go to Setup →").clicked() {
                        self.current_page = Page::Setup;
                    }
                },
            );
            return;
        };

        let version = layout
            .read_current()
            .map(|c| c.active)
            .unwrap_or_else(|_| compiled_version().to_string());

        let status_target = self.voice_target.status_target();
        let statuses = voice_engine_statuses(&layout, &version, status_target);
        let installed = installed_voice_models(&layout);

        // Card 1: Quick Recommended Voice Pack + compact Platform dropdown
        let rec_models = self.drive_profile.recommended_voice_models();
        let rec_bytes: u64 = rec_models
            .iter()
            .filter_map(|id| curated_voice_models().iter().find(|m| m.id == *id))
            .map(|m| m.size_bytes)
            .sum();

        let cur_voice_target = self.voice_target;
        let mut new_voice_target: Option<VoiceTargetChoice> = None;
        let mut install_recommended_voice = false;

        section_card(
            ui,
            "Quick Voice Setup",
            Some(
                "One click installs the recommended voice engines and models for your setup mode.",
            ),
            |ui| {
                egui::ComboBox::from_id_salt("voice-platform-combo")
                    .selected_text(cur_voice_target.label())
                    .width(210.0)
                    .show_ui(ui, |ui| {
                        for t in EngineTarget::ALL {
                            let choice = VoiceTargetChoice::Single(t);
                            let label = if Some(t) == EngineTarget::current_host() {
                                format!("{} (this host)", t.dir_name())
                            } else if t == EngineTarget::LINUX_ARM64 {
                                "linux-arm64 (Raspberry Pi)".to_string()
                            } else {
                                t.dir_name()
                            };
                            if ui
                                .selectable_label(cur_voice_target == choice, label)
                                .clicked()
                            {
                                new_voice_target = Some(choice);
                            }
                        }
                        if ui
                            .selectable_label(
                                cur_voice_target == VoiceTargetChoice::AllPlatforms,
                                "All 6 platforms (portable)",
                            )
                            .clicked()
                        {
                            new_voice_target = Some(VoiceTargetChoice::AllPlatforms);
                        }
                    });
                ui.label(RichText::new("Platform:").size(12.0).color(TEXT_SECONDARY));
            },
            |ui| {
                self.render_inline_engine_progress(ui);

                list_row(ui, true, |ui| {
                    ui.horizontal(|ui| {
                        let left_w = (ui.available_width() - 220.0).max(160.0);
                        ui.vertical(|ui| {
                            ui.set_min_width(left_w);
                            ui.set_max_width(left_w);
                            ui.label(
                                RichText::new(format!("{} Voice Pack", self.drive_profile.label()))
                                    .size(13.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "Includes {} ({} weights + native engines)",
                                        rec_models.join(", "),
                                        format_bytes(rec_bytes)
                                    ))
                                    .size(12.0)
                                    .color(TEXT_SECONDARY),
                                )
                                .wrap(),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(ui, !self.job_running, "Install Recommended Pack")
                                .clicked()
                            {
                                install_recommended_voice = true;
                            }
                        });
                    });
                });
            },
        );
        if let Some(vt) = new_voice_target {
            self.voice_target = vt;
        }
        if install_recommended_voice {
            let prof = self.drive_profile;
            let targets = self.voice_target.resolve();
            let ver = version.clone();
            let lay = layout.clone();
            let label = format!("Installing {} voice pack", prof.label());
            self.spawn_voice_job(&label, move |tx, prog| {
                let engines = prof.recommended_voice_engines();
                let models = prof.recommended_voice_models();
                let total_steps = engines.len() * targets.len() + models.len();
                let mut step = 0usize;

                for &eng in engines {
                    for &target in &targets {
                        step += 1;
                        if !eng.supports_target(target) {
                            continue;
                        }
                        let asset_name = format!("{} ({})", eng.id(), target.dir_name());
                        if let Some(p) = prog.lock().unwrap().as_mut() {
                            p.asset_idx = step;
                            p.asset_total = total_steps;
                            p.current_asset = asset_name.clone();
                            p.bytes_done = 0;
                            p.bytes_total = None;
                        }
                        let prog_cb = prog.clone();
                        match install_voice_engine_with_progress(
                            &lay,
                            &ver,
                            eng,
                            target,
                            move |dp| {
                                if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                                    p.bytes_done = dp.bytes_done;
                                    p.bytes_total = dp.bytes_total;
                                }
                            },
                        ) {
                            Ok(_) => {
                                let _ = tx.send(Job::Log(format!("✓ Installed {asset_name}")));
                            }
                            Err(e) => {
                                let _ = tx.send(Job::Log(format!(
                                    "✗ Failed installing {asset_name}: {e}"
                                )));
                            }
                        }
                    }
                }

                for &mid in models {
                    step += 1;
                    if let Some(p) = prog.lock().unwrap().as_mut() {
                        p.asset_idx = step;
                        p.asset_total = total_steps;
                        p.current_asset = mid.to_string();
                        p.bytes_done = 0;
                        p.bytes_total = None;
                    }
                    let prog_cb = prog.clone();
                    match download_voice_model_with_progress(&lay, mid, move |dp| {
                        if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                            p.bytes_done = dp.bytes_done;
                            p.bytes_total = dp.bytes_total;
                        }
                    }) {
                        Ok(_) => {
                            let _ = tx.send(Job::Log(format!("✓ Verified & installed '{mid}'")));
                        }
                        Err(e) => {
                            let _ = tx.send(Job::Log(format!("✗ Failed downloading '{mid}': {e}")));
                        }
                    }
                }
            });
        }

        ui.add_space(16.0);

        // Card 2: Speech & Tool Models (clean row list — downloading auto-installs missing engine)
        let mut model_to_download: Option<(String, VoiceEngineKind, bool)> = None;
        let mut model_to_remove: Option<String> = None;
        let mut set_active_stt: Option<String> = None;
        let mut set_active_tts: Option<String> = None;
        let mut engine_to_install: Option<VoiceEngineKind> = None;

        section_card(
            ui,
            "Speech & Tool Models",
            Some("Downloading any model automatically installs its native engine if needed."),
            |ui| {
                ui.label(
                    RichText::new(format!("{} installed", installed.len()))
                        .size(11.5)
                        .color(TEXT_MUTED),
                );
            },
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    for f in VoiceRoleFilter::ALL {
                        if filter_chip(ui, f.label(), self.voice_role_filter == f).clicked() {
                            self.voice_role_filter = f;
                        }
                    }
                });
                ui.add_space(10.0);

                for (idx, spec) in curated_voice_models()
                    .iter()
                    .filter(|s| self.voice_role_filter.matches(s.role))
                    .enumerate()
                {
                    if idx > 0 {
                        ui.add_space(6.0);
                    }
                    let is_installed = installed.iter().any(|m| m.id == spec.id);
                    let eng_ready = statuses
                        .iter()
                        .any(|s| s.engine == spec.engine && s.installed);

                    list_row(ui, false, |ui| {
                        ui.horizontal(|ui| {
                            let left_w = (ui.available_width() - 270.0).max(160.0);
                            ui.vertical(|ui| {
                                ui.set_min_width(left_w);
                                ui.set_max_width(left_w);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(spec.display_name)
                                            .size(13.5)
                                            .strong()
                                            .color(TEXT_PRIMARY),
                                    )
                                    .wrap(),
                                )
                                .on_hover_text(format!(
                                    "Engine: {} · License: {} · Languages: {}",
                                    spec.engine.id(),
                                    spec.license,
                                    spec.languages.join(", ")
                                ));
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(spec.summary)
                                            .size(11.5)
                                            .color(TEXT_SECONDARY),
                                    )
                                    .wrap(),
                                );
                                if !eng_ready {
                                    ui.label(
                                        RichText::new(format!(
                                            "Auto-installs {} engine on download",
                                            spec.engine.id()
                                        ))
                                        .size(10.5)
                                        .color(TEXT_MUTED),
                                    );
                                }
                            });

                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.allocate_ui_with_layout(
                                    Vec2::new(112.0, 28.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        if is_installed {
                                            if ghost_remove_button(
                                                ui,
                                                !self.job_running,
                                                "Remove model",
                                            )
                                            .clicked()
                                            {
                                                model_to_remove = Some(spec.id.to_string());
                                            }
                                            let is_active = match spec.role {
                                                VoiceRole::Stt => {
                                                    self.voice_prefs.active_stt_model.as_deref()
                                                        == Some(spec.id)
                                                }
                                                VoiceRole::Tts => {
                                                    self.voice_prefs.active_tts_model.as_deref()
                                                        == Some(spec.id)
                                                }
                                                VoiceRole::ToolRouter => {
                                                    self.voice_prefs.needle_fast_path
                                                }
                                            };
                                            if is_active {
                                                pill(ui, "Active", SUCCESS, SUCCESS_BG);
                                            } else {
                                                match spec.role {
                                                    VoiceRole::Stt => {
                                                        if row_action_button(ui, true, false, "Use")
                                                            .clicked()
                                                        {
                                                            set_active_stt =
                                                                Some(spec.id.to_string());
                                                        }
                                                    }
                                                    VoiceRole::Tts => {
                                                        if row_action_button(ui, true, false, "Use")
                                                            .clicked()
                                                        {
                                                            set_active_tts =
                                                                Some(spec.id.to_string());
                                                        }
                                                    }
                                                    VoiceRole::ToolRouter => {
                                                        pill(ui, "Ready", SUCCESS, SUCCESS_BG);
                                                    }
                                                }
                                            }
                                        } else if row_action_button(
                                            ui,
                                            !self.job_running,
                                            true,
                                            "Download",
                                        )
                                        .clicked()
                                        {
                                            model_to_download = Some((
                                                spec.id.to_string(),
                                                spec.engine,
                                                !eng_ready,
                                            ));
                                        }
                                    },
                                );

                                // Role pill
                                ui.allocate_ui_with_layout(
                                    Vec2::new(62.0, 24.0),
                                    Layout::centered_and_justified(egui::Direction::LeftToRight),
                                    |ui| {
                                        let (lbl, fg, bg) = match spec.role {
                                            VoiceRole::Stt => ("STT", ACCENT_LIGHT, ACCENT_BG),
                                            VoiceRole::ToolRouter => ("Tool", PURPLE, PURPLE_BG),
                                            VoiceRole::Tts => ("TTS", SUCCESS, SUCCESS_BG),
                                        };
                                        pill(ui, lbl, fg, bg);
                                    },
                                );

                                // Size
                                ui.allocate_ui_with_layout(
                                    Vec2::new(72.0, 24.0),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format_bytes(spec.size_bytes))
                                                .size(12.0)
                                                .color(TEXT_SECONDARY),
                                        );
                                    },
                                );
                            });
                        });
                    });
                }
            },
        );

        ui.add_space(16.0);

        // Card 3: Collapsible Advanced Voice Routing & Engine Binaries
        let eng_ready_count = statuses.iter().filter(|s| s.installed).count();
        section_card(
            ui,
            "Advanced Voice Options",
            Some("Home Assistant tool routing, keyword biasing, and engine binaries."),
            |_| {},
            |ui| {
                ui.collapsing("Home Assistant routing & Whistle keywords", |ui| {
                    let mut prefs_dirty = false;
                    if ui
                        .checkbox(
                            &mut self.voice_prefs.needle_fast_path,
                            "Use Needle 3 fast-path tool router (~30 ms CPU check before waking the LLM)",
                        )
                        .changed()
                    {
                        prefs_dirty = true;
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("After a Home Assistant tool runs:")
                                .size(12.0)
                                .color(TEXT_SECONDARY),
                        );
                        if ui
                            .radio_value(
                                &mut self.voice_prefs.needle_reply_mode,
                                NeedleReplyMode::ChatLlm,
                                "Natural LLM reply",
                            )
                            .changed()
                        {
                            prefs_dirty = true;
                        }
                        if ui
                            .radio_value(
                                &mut self.voice_prefs.needle_reply_mode,
                                NeedleReplyMode::FastConfirm,
                                "Instant confirm (no LLM wake-up)",
                            )
                            .changed()
                        {
                            prefs_dirty = true;
                        }
                    });
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Room & device keywords (improves Whistle recognition):")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                    ui.horizontal(|ui| {
                        let w = (ui.available_width() - 80.0).max(160.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut self.voice_keywords_input)
                                .hint_text("kitchen lights, living room fan, garage door")
                                .desired_width(w),
                        );
                        if row_action_button(ui, true, false, "Save").clicked() {
                            self.voice_prefs.whistle_keywords = self
                                .voice_keywords_input
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                            prefs_dirty = true;
                        }
                    });
                    ui.label(
                        RichText::new(format!(
                            "Wyoming TCP ports: STT :{}  ·  TTS :{}",
                            self.voice_prefs.wyoming_stt_port, self.voice_prefs.wyoming_tts_port
                        ))
                        .size(11.0)
                        .color(TEXT_MUTED),
                    );
                    if prefs_dirty {
                        match self.voice_prefs.save(&layout) {
                            Ok(()) => self.log("✓ Saved voice preferences"),
                            Err(e) => self.log(format!("[error] save voice prefs: {e}")),
                        }
                    }
                });

                ui.add_space(6.0);
                ui.collapsing(
                    format!(
                        "Voice engine binaries ({eng_ready_count}/{} installed for {})",
                        statuses.len(),
                        status_target.dir_name()
                    ),
                    |ui| {
                        for (idx, st) in statuses.iter().enumerate() {
                            if idx > 0 {
                                ui.add_space(6.0);
                            }
                            let powers = match st.engine {
                                VoiceEngineKind::Whistle => "Whistle STT + Needle 3 Tool Router",
                                VoiceEngineKind::WhisperCpp => "whisper.cpp GGML models",
                                VoiceEngineKind::Piper => "Piper neural voices",
                                VoiceEngineKind::SherpaOnnx => "Kokoro TTS, Moonshine & SenseVoice",
                            };
                            list_row(ui, false, |ui| {
                                ui.horizontal(|ui| {
                                    let left_w = (ui.available_width() - 200.0).max(140.0);
                                    ui.vertical(|ui| {
                                        ui.set_min_width(left_w);
                                        ui.set_max_width(left_w);
                                        ui.label(
                                            RichText::new(st.engine.id())
                                                .size(13.0)
                                                .strong()
                                                .color(TEXT_PRIMARY),
                                        );
                                        ui.label(
                                            RichText::new(powers).size(11.5).color(TEXT_SECONDARY),
                                        );
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if st.supported
                                            || self.voice_target == VoiceTargetChoice::AllPlatforms
                                        {
                                            let lbl =
                                                if st.installed { "Reinstall" } else { "Install" };
                                            if row_action_button(
                                                ui,
                                                !self.job_running,
                                                !st.installed,
                                                lbl,
                                            )
                                            .clicked()
                                            {
                                                engine_to_install = Some(st.engine);
                                            }
                                        }
                                        if st.installed {
                                            pill(ui, "Installed", SUCCESS, SUCCESS_BG);
                                        } else if !st.supported {
                                            pill(ui, "N/A", TEXT_MUTED, BG_CARD);
                                        } else {
                                            pill(ui, "Missing", TEXT_MUTED, BG_CARD);
                                        }
                                    });
                                });
                            });
                        }
                    },
                );
            },
        );

        // Execute deferred voice actions
        if let Some(id) = set_active_stt {
            self.voice_prefs.active_stt_model = Some(id.clone());
            match self.voice_prefs.save(&layout) {
                Ok(()) => self.log(format!("✓ Active STT set to '{id}'")),
                Err(e) => self.log(format!("[error] save voice prefs: {e}")),
            }
        }
        if let Some(id) = set_active_tts {
            self.voice_prefs.active_tts_model = Some(id.clone());
            match self.voice_prefs.save(&layout) {
                Ok(()) => self.log(format!("✓ Active TTS set to '{id}'")),
                Err(e) => self.log(format!("[error] save voice prefs: {e}")),
            }
        }
        if let Some(id) = model_to_remove {
            match remove_voice_model(&layout, &id) {
                Ok(_) => self.log(format!("Removed voice model '{id}'")),
                Err(e) => self.log(format!("[error] remove voice model: {e}")),
            }
        }
        if let Some(eng) = engine_to_install {
            let targets = self.voice_target.resolve();
            let ver = version.clone();
            let lay = layout.clone();
            let label = format!("Installing {} ({})", eng.id(), self.voice_target.label());
            self.spawn_voice_job(&label, move |tx, prog| {
                let valid: Vec<EngineTarget> = targets
                    .into_iter()
                    .filter(|t| eng.supports_target(*t))
                    .collect();
                let total = valid.len();
                for (i, target) in valid.into_iter().enumerate() {
                    let asset_name = format!("{} ({})", eng.id(), target.dir_name());
                    if let Some(p) = prog.lock().unwrap().as_mut() {
                        p.asset_idx = i + 1;
                        p.asset_total = total;
                        p.current_asset = asset_name.clone();
                        p.bytes_done = 0;
                        p.bytes_total = None;
                    }
                    let prog_cb = prog.clone();
                    match install_voice_engine_with_progress(&lay, &ver, eng, target, move |dp| {
                        if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                            p.bytes_done = dp.bytes_done;
                            p.bytes_total = dp.bytes_total;
                        }
                    }) {
                        Ok(_) => {
                            let _ = tx.send(Job::Log(format!("✓ Installed {asset_name}")));
                        }
                        Err(e) => {
                            let _ =
                                tx.send(Job::Log(format!("✗ Failed installing {asset_name}: {e}")));
                        }
                    }
                }
            });
        }
        if let Some((mid, eng, needs_engine)) = model_to_download {
            let targets = self.voice_target.resolve();
            let ver = version.clone();
            let lay = layout.clone();
            let label = if needs_engine {
                format!("Installing {} engine + {}", eng.id(), mid)
            } else {
                format!("Downloading {mid}")
            };
            self.spawn_voice_job(&label, move |tx, prog| {
                let engine_targets: Vec<EngineTarget> = if needs_engine {
                    targets
                        .into_iter()
                        .filter(|t| eng.supports_target(*t))
                        .collect()
                } else {
                    Vec::new()
                };
                let total = engine_targets.len() + 1;
                let mut idx = 0usize;
                for target in engine_targets {
                    idx += 1;
                    let asset = format!("{} ({})", eng.id(), target.dir_name());
                    if let Some(p) = prog.lock().unwrap().as_mut() {
                        p.asset_idx = idx;
                        p.asset_total = total;
                        p.current_asset = asset.clone();
                        p.bytes_done = 0;
                        p.bytes_total = None;
                    }
                    let prog_cb = prog.clone();
                    if let Err(e) =
                        install_voice_engine_with_progress(&lay, &ver, eng, target, move |dp| {
                            if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                                p.bytes_done = dp.bytes_done;
                                p.bytes_total = dp.bytes_total;
                            }
                        })
                    {
                        let _ = tx.send(Job::Log(format!("✗ Failed installing {asset}: {e}")));
                    } else {
                        let _ = tx.send(Job::Log(format!("✓ Installed {asset}")));
                    }
                }
                idx += 1;
                if let Some(p) = prog.lock().unwrap().as_mut() {
                    p.asset_idx = idx;
                    p.asset_total = total;
                    p.current_asset = mid.clone();
                    p.bytes_done = 0;
                    p.bytes_total = None;
                }
                let prog_cb = prog.clone();
                match download_voice_model_with_progress(&lay, &mid, move |dp| {
                    if let Some(p) = prog_cb.lock().unwrap().as_mut() {
                        p.bytes_done = dp.bytes_done;
                        p.bytes_total = dp.bytes_total;
                    }
                }) {
                    Ok(_) => {
                        let _ = tx.send(Job::Log(format!("✓ Verified & installed '{mid}'")));
                    }
                    Err(e) => {
                        let _ = tx.send(Job::Log(format!("✗ Download '{mid}' failed: {e}")));
                    }
                }
            });
        }

        let (back, next) = wizard_footer(
            ui,
            Some("← Back to Models"),
            Some(("Continue to Launch →", true)),
        );
        if back {
            self.current_page = Page::Models;
        }
        if next {
            self.current_page = Page::Home;
        }
    }

    // ----------------------------------------------------------------
    // Step 4 · Launch
    // ----------------------------------------------------------------

    fn render_page_launch(&mut self, ui: &mut Ui) {
        let ready = self.readiness();
        let voice_models = self
            .layout()
            .map(installed_voice_models)
            .unwrap_or_default();
        let has_needle = voice_models.iter().any(|m| m.id == "needle3");
        let models_or_needle_ok =
            ready.models_ok || (self.drive_profile == DriveProfile::HomeAssistant && has_needle);
        let all_ready =
            ready.drive_ok && ready.engine_ok && ready.runtime_ok && models_or_needle_ok;

        let card_w = ui.available_width().clamp(280.0, 680.0);
        Frame::new()
            .fill(BG_CARD)
            .stroke(Stroke::new(1.0_f32, BORDER))
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(32, 28))
            .show(ui, |ui| {
                ui.set_min_width((card_w - 64.0).max(220.0));
                ui.set_max_width((card_w - 64.0).max(220.0));

                ui.vertical_centered(|ui| {
                    if let Some(tex) = &self.mascot {
                        ui.add(egui::Image::new(tex).fit_to_exact_size(Vec2::new(88.0, 88.0)));
                        ui.add_space(10.0);
                    }
                    pill(ui, self.drive_profile.label(), ACCENT_LIGHT, ACCENT_BG);
                    ui.add_space(8.0);

                    if all_ready {
                        ui.label(
                            RichText::new("Your USBuddy stick is ready")
                                .size(22.0)
                                .strong()
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!(
                                "{} LLM(s)  ·  {} voice pack(s)  ·  {}",
                                ready.model_count,
                                voice_models.len(),
                                ready
                                    .drive_root
                                    .as_ref()
                                    .map(|p| format_path(p))
                                    .unwrap_or_default()
                            ))
                            .size(12.5)
                            .color(TEXT_SECONDARY),
                        );
                        ui.add_space(18.0);

                        let (cmd, hint) = match self.drive_profile {
                            DriveProfile::HomeAssistant => (
                                "./USBuddy-HA.sh".to_string(),
                                "Plug into your Raspberry Pi or Linux host and run ./USBuddy-HA.sh (or start the HAOS Add-on). Home Assistant connects on Ollama :8765, Wyoming STT :10300, and TTS :10200.",
                            ),
                            DriveProfile::MimirMeetings => (
                                launcher_filename_for_host().to_string(),
                                "Record calls with `mimir start --tail`, then open USBuddy with the Mimir Meeting Notes persona.",
                            ),
                            DriveProfile::AllInOne => (
                                format!("{}   ·   ./USBuddy-HA.sh", launcher_filename_for_host()),
                                "Double-click the desktop launcher on any laptop, or run ./USBuddy-HA.sh headless on a Raspberry Pi.",
                            ),
                            DriveProfile::ChatOnTheGo => (
                                launcher_filename_for_host().to_string(),
                                "Double-click the launcher at the root of your USB drive on any machine — no installation required.",
                            ),
                        };

                        Frame::new()
                            .fill(BG_INPUT)
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(18, 10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(cmd)
                                        .monospace()
                                        .size(14.5)
                                        .strong()
                                        .color(TEXT_PRIMARY),
                                );
                            });

                        ui.add_space(10.0);
                        ui.add(
                            egui::Label::new(
                                RichText::new(hint).size(12.5).color(TEXT_SECONDARY),
                            )
                            .wrap(),
                        );
                        ui.add_space(18.0);

                        let can_eject = ready
                            .drive_root
                            .as_deref()
                            .is_some_and(|root| self.is_drive_ejectable(root));
                        let busy_now = self.job_running || self.queue.has_active_work();
                        let eject_primary = self.drive_profile == DriveProfile::HomeAssistant;
                        ui.horizontal(|ui| {
                            if can_eject && eject_primary {
                                if primary_button(ui, !busy_now, "Safely Eject Drive")
                                    .on_disabled_hover_text(
                                        "Wait for active downloads or installs to finish before ejecting.",
                                    )
                                    .clicked()
                                {
                                    self.action_eject_drive();
                                }
                                if let Some(root) = ready.drive_root.as_ref()
                                    && secondary_button(ui, true, "Open Drive Folder").clicked()
                                {
                                    self.action_reveal_drive(root.clone());
                                }
                            } else {
                                if let Some(root) = ready.drive_root.as_ref()
                                    && primary_button(ui, true, "Open Drive Folder").clicked()
                                {
                                    self.action_reveal_drive(root.clone());
                                }
                                if can_eject
                                    && secondary_button(ui, !busy_now, "Safely Eject Drive")
                                        .on_disabled_hover_text(
                                            "Wait for active downloads or installs to finish before ejecting.",
                                        )
                                        .clicked()
                                {
                                    self.action_eject_drive();
                                }
                            }
                        });
                    } else {
                        ui.label(
                            RichText::new("Almost ready")
                                .size(22.0)
                                .strong()
                                .color(WARNING),
                        );
                        ui.label(
                            RichText::new("Finish the remaining steps below to launch from this stick.")
                                .size(12.5)
                                .color(TEXT_SECONDARY),
                        );
                        ui.add_space(16.0);

                        let steps = [
                            ("USB drive selected & initialised", ready.drive_ok),
                            ("Inference engine installed", ready.engine_ok),
                            ("USBuddy runtime installed", ready.runtime_ok),
                            ("At least one model downloaded", models_or_needle_ok),
                        ];
                        for (label, ok) in steps {
                            ui.horizontal(|ui| {
                                if ok {
                                    ui.colored_label(SUCCESS, RichText::new("✓").size(14.0).strong());
                                } else {
                                    ui.colored_label(TEXT_MUTED, RichText::new("○").size(14.0));
                                }
                                ui.label(
                                    RichText::new(label).size(13.0).color(if ok {
                                        TEXT_PRIMARY
                                    } else {
                                        TEXT_SECONDARY
                                    }),
                                );
                            });
                            ui.add_space(2.0);
                        }

                        ui.add_space(18.0);
                        let (next_page, cta) = if !(ready.drive_ok && ready.engine_ok && ready.runtime_ok) {
                            (Page::Setup, "Go to Setup →")
                        } else {
                            (Page::Models, "Go to Models →")
                        };
                        if primary_button(ui, true, cta).clicked() {
                            self.current_page = next_page;
                        }
                    }
                });
            });
    }

    // ----------------------------------------------------------------
    // Settings (single canonical page)
    // ----------------------------------------------------------------

    fn render_page_settings(&mut self, ui: &mut Ui) {
        let has_drive = self.layout().is_some();
        let mut reprobe = false;

        section_card(
            ui,
            "Download Concurrency",
            Some(
                "Automatically scales parallel downloads to match your drive's sustained write speed and host RAM/CPU.",
            ),
            |ui| {
                if has_drive && row_action_button(ui, true, false, "Re-probe drive").clicked() {
                    reprobe = true;
                }
            },
            |ui| {
                let mut changed = false;
                let auto_label = match &self.storage_profile {
                    Some(p) => format!(
                        "Auto ({} — {})",
                        p.recommended_concurrency,
                        p.summary_badge()
                    ),
                    None => "Auto (probes target drive on selection)".to_string(),
                };
                if ui
                    .radio_value(
                        &mut self.concurrency_mode,
                        ConcurrencyMode::Auto,
                        auto_label,
                    )
                    .clicked()
                {
                    changed = true;
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new("Manual override:")
                            .size(12.0)
                            .color(TEXT_SECONDARY),
                    );
                    for n in 1..=MAX_DOWNLOAD_CONCURRENCY {
                        let lbl = if n == 1 {
                            "1 (serial)".to_string()
                        } else {
                            format!("{n} parallel")
                        };
                        if filter_chip(
                            ui,
                            &lbl,
                            self.concurrency_mode == ConcurrencyMode::Manual(n),
                        )
                        .clicked()
                        {
                            self.concurrency_mode = ConcurrencyMode::Manual(n);
                            changed = true;
                        }
                    }
                });
                if changed {
                    self.apply_concurrency_mode();
                }
                if let Some(p) = &self.storage_profile {
                    ui.add_space(6.0);
                    ui.label(RichText::new(&p.reason).size(11.5).color(TEXT_MUTED));
                }
            },
        );
        if reprobe {
            self.maybe_probe_storage(true);
        }

        ui.add_space(16.0);

        section_card(
            ui,
            "Catalog Source",
            Some("Remote JSON URL checked when clicking Refresh catalog."),
            |_| {},
            |ui| {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 130.0).max(160.0);
                    ui.add(
                        egui::TextEdit::singleline(&mut self.catalog_url)
                            .margin(Margin::symmetric(10, 7))
                            .desired_width(w),
                    );
                    if secondary_button(ui, true, "Reset").clicked() {
                        self.catalog_url = DEFAULT_CATALOG_URL.into();
                    }
                });
            },
        );

        ui.add_space(16.0);

        section_card(
            ui,
            "Model License Acceptance",
            Some("Controls whether model licenses are accepted automatically before download."),
            |_| {},
            |ui| {
                ui.radio_value(
                    &mut self.license_scope,
                    usbuddy_core::license::LicenseScope::All,
                    "All — accept any license up front",
                );
                ui.radio_value(
                    &mut self.license_scope,
                    usbuddy_core::license::LicenseScope::PermissiveOnly,
                    "Permissive only — auto-accept Apache / MIT / BSD; prompt for others",
                );
                ui.radio_value(
                    &mut self.license_scope,
                    usbuddy_core::license::LicenseScope::None,
                    "None — prompt before every model",
                );
                ui.add_space(10.0);
                if secondary_button(ui, self.layout().is_some(), "Save to drive").clicked() {
                    self.action_write_license();
                }
            },
        );
    }

    // ----------------------------------------------------------------
    // Shared helpers
    // ----------------------------------------------------------------

    pub(crate) fn readiness(&self) -> Readiness {
        let mut r = Readiness::default();
        let Some(layout) = self.layout() else {
            r.missing.push("Drive not picked".into());
            return r;
        };
        let Ok(current) = layout.read_current() else {
            r.missing.push("Drive not initialised".into());
            return r;
        };
        r.drive_ok = true;
        let host = EngineTarget::current_host();
        let host_engine = host
            .and_then(|h| self.engines.iter().find(|s| s.target == h))
            .map(|s| s.installed)
            .unwrap_or(false);
        if host_engine {
            r.engine_ok = true;
        } else {
            r.missing.push("Engine not installed for this host".into());
        }
        let host_arch_dir = host.map(|h| h.dir_name());
        let runtime_path = host_arch_dir.as_ref().map(|d| {
            layout
                .version_dir(&current.active)
                .join("bin")
                .join(d)
                .join(if cfg!(windows) {
                    "usbuddy-runtime.exe"
                } else {
                    "usbuddy-runtime"
                })
        });
        if let Some(p) = runtime_path.as_ref() {
            if p.exists() {
                r.runtime_ok = true;
            } else {
                r.missing.push("USBuddy runtime not installed".into());
            }
        }
        let models = std::fs::read_dir(layout.models_dir())
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .filter(|e| {
                        e.file_name()
                            .to_str()
                            .map(|n| n.ends_with(".gguf"))
                            .unwrap_or(false)
                    })
                    .count()
            })
            .unwrap_or(0);
        if models > 0 {
            r.models_ok = true;
            r.model_count = models;
        } else {
            r.missing.push("No models downloaded yet".into());
        }
        r.drive_root = Some(layout.root().to_path_buf());
        r
    }

    /// Returns true whenever `root` looks like a removable or external mount
    /// that can be safely ejected (handles macOS `/Volumes/<drive>` SSDs and
    /// USB-C NVMe enclosures that report `is_removable == false` in sysinfo).
    fn is_drive_ejectable(&self, root: &std::path::Path) -> bool {
        if self
            .storage_profile
            .as_ref()
            .is_some_and(|p| p.is_removable)
        {
            return true;
        }
        let s = root.to_string_lossy();
        #[cfg(target_os = "macos")]
        {
            s.starts_with("/Volumes/") && s.len() > "/Volumes/".len()
        }
        #[cfg(target_os = "linux")]
        {
            s.starts_with("/media/") || s.starts_with("/run/media/") || s.starts_with("/mnt/")
        }
        #[cfg(target_os = "windows")]
        {
            let bytes = s.as_bytes();
            bytes.len() >= 2 && bytes[1] == b':' && !bytes[0].eq_ignore_ascii_case(&b'C')
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
        {
            let _ = s;
            false
        }
    }

    fn action_reveal_drive(&mut self, root: PathBuf) {
        let result = if cfg!(target_os = "macos") {
            std::process::Command::new("open").arg(&root).spawn()
        } else if cfg!(target_os = "windows") {
            std::process::Command::new("explorer").arg(&root).spawn()
        } else {
            std::process::Command::new("xdg-open").arg(&root).spawn()
        };
        if let Err(e) = result {
            self.log(format!("[error] could not open file manager: {e}"));
        }
    }
}

fn format_queue_detail(item: &QueueItem) -> String {
    match (&item.status, item.bytes_total) {
        (QueueStatus::Failed(e), _) => e.clone(),
        (QueueStatus::Canceled, _) => format!("Canceled at {}", format_bytes(item.bytes_done)),
        (QueueStatus::Done, Some(t)) => format!("Verified · {}", format_bytes(t)),
        (QueueStatus::Done, None) => format!("Verified · {}", format_bytes(item.bytes_done)),
        (_, Some(total)) => {
            let mut s = format!(
                "{} / {}",
                format_bytes(item.bytes_done),
                format_bytes(total)
            );
            if let Some(rate) = item.bytes_per_sec() {
                s.push_str(&format!("  ·  {}/s", format_bytes(rate as u64)));
            }
            if let Some(eta) = item.eta_seconds() {
                s.push_str(&format!("  ·  ETA {}", format_duration_secs(eta)));
            }
            s
        }
        _ => format_bytes(item.bytes_done),
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui;
    use tempfile::tempdir;

    use super::*;
    use crate::ui_kit;

    /// Headless layout regression test: renders all 5 pages at both default
    /// (1120x760) and minimum (860x560) viewport sizes and verifies that NO
    /// text galley collapses into a narrow vertical ribbon (like the Grid
    /// bug) and NO painted shape overflows horizontally past the viewport.
    #[test]
    fn all_pages_layout_cleanly_without_collapsed_text_or_overflow() {
        let tmp = tempdir().unwrap();
        let layout = usbuddy_core::layout::DriveLayout::new(tmp.path().to_path_buf());
        layout.initialize_structure("0.1.5").unwrap();

        let pages = [
            Page::Setup,
            Page::Models,
            Page::Voice,
            Page::Home,
            Page::Settings,
        ];
        let viewports = [(1120.0_f32, 760.0_f32), (860.0_f32, 560.0_f32)];

        for (vw, vh) in viewports {
            let ctx = egui::Context::default();
            ui_kit::install_fonts(&ctx);
            ui_kit::apply_theme(&ctx);

            let mut app = App::new(Some(tmp.path().to_path_buf()));

            // 1. Verify all 4 Guided Mode steps (across Home Assistant Pi 4 & Chat on the Go)
            for (profile, hw) in [
                (DriveProfile::HomeAssistant, RamPreviewTarget::Pi4_4Gb),
                (DriveProfile::ChatOnTheGo, RamPreviewTarget::ThisHost),
                (DriveProfile::MimirMeetings, RamPreviewTarget::ThisHost),
                (DriveProfile::AllInOne, RamPreviewTarget::Pi5_8Gb),
            ] {
                app.ui_mode = UiMode::Guided;
                app.current_page = Page::Setup;
                app.drive_profile = profile;
                app.ram_preview = hw;
                app.sync_wizard_recipe_defaults();
                for step in WizardStep::ALL {
                    app.wizard_step = step;
                    let mut raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(vw, vh),
                        )),
                        ..Default::default()
                    };
                    let mut output = None;
                    for _ in 0..2 {
                        let out = ctx.run_ui(raw.take(), |ui| {
                            app.render_nav_rail(ui);
                            app.render_bottom_bar_and_log(ui);
                            app.render_main(ui);
                        });
                        output = Some(out);
                    }
                    let label = format!("Guided/{}/{}", profile.id(), step.title());
                    for clipped in &output.unwrap().shapes {
                        check_shape_sanity(&clipped.shape, vw, &label);
                    }
                }
            }

            // 2. Verify all 5 Advanced Mode pages
            app.ui_mode = UiMode::Advanced;
            for page in pages {
                app.current_page = page;
                let mut raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(vw, vh),
                    )),
                    ..Default::default()
                };
                let mut output = None;
                for _ in 0..2 {
                    let out = ctx.run_ui(raw.take(), |ui| {
                        app.render_nav_rail(ui);
                        app.render_bottom_bar_and_log(ui);
                        app.render_main(ui);
                    });
                    output = Some(out);
                }
                let out = output.unwrap();
                for clipped in &out.shapes {
                    check_shape_sanity(&clipped.shape, vw, page.title());
                }
            }
        }
    }

    fn check_shape_sanity(shape: &egui::epaint::Shape, vw: f32, page_name: &str) {
        match shape {
            egui::epaint::Shape::Vec(children) => {
                for ch in children {
                    check_shape_sanity(ch, vw, page_name);
                }
            }
            egui::epaint::Shape::Text(text_shape) => {
                let sz = text_shape.galley.size();
                let text = text_shape.galley.text();
                let rect = text_shape.visual_bounding_rect();
                if text.is_empty() || !rect.is_finite() {
                    return;
                }
                assert!(
                    !(sz.y > 70.0 && sz.x < 70.0),
                    "Collapsed vertical text ribbon on page '{page_name}' at width {vw}: size={sz:?}, text={text:?}"
                );
                assert!(
                    rect.max.x <= vw + 2.0,
                    "Text overflows viewport on page '{page_name}' at width {vw}: rect={rect:?}, text={text:?}",
                );
                assert!(
                    rect.min.x >= -2.0,
                    "Text clips left edge on page '{page_name}' at width {vw}: rect={rect:?}, text={text:?}",
                );
            }
            _ => {}
        }
    }

    #[test]
    fn detects_drive_pull_cancels_active_and_recovers_on_replug() {
        let tmp = tempdir().unwrap();
        let drive_path = tmp.path().join("USBUDDY_TEST");
        std::fs::create_dir_all(&drive_path).unwrap();

        let mut app = App::new(Some(drive_path.clone()));
        assert!(app.layout().is_some());
        assert!(!app.is_drive_disconnected());

        // Simulate drive pull / unmount.
        std::fs::remove_dir_all(&drive_path).unwrap();
        app.last_drive_check = std::time::Instant::now() - std::time::Duration::from_secs(5);
        app.poll_drive_presence();

        assert!(app.layout().is_none());
        assert!(app.is_drive_disconnected());

        // Verify the disconnected banner renders cleanly without overflow.
        let ctx = egui::Context::default();
        ui_kit::install_fonts(&ctx);
        ui_kit::apply_theme(&ctx);
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1120.0, 760.0),
            )),
            ..Default::default()
        };
        let out = ctx.run_ui(raw.take(), |ui| {
            app.render_nav_rail(ui);
            app.render_bottom_bar_and_log(ui);
            app.render_main(ui);
        });
        for clipped in &out.shapes {
            check_shape_sanity(&clipped.shape, 1120.0, "DisconnectedBanner");
        }

        // Simulate plugging the drive back in.
        std::fs::create_dir_all(&drive_path).unwrap();
        app.last_drive_check = std::time::Instant::now() - std::time::Duration::from_secs(5);
        app.poll_drive_presence();

        assert!(app.layout().is_some());
        assert!(!app.is_drive_disconnected());
    }
}
