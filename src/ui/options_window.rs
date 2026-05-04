//! egui-based Options window.
//!
//! This module owns the **UI thread** of the application. egui is
//! immediate-mode: every frame we read the current `Config` snapshot, render
//! the form, and if the user changed anything we push the new config back
//! into `SharedConfig` (which persists to disk + bumps the version counter).
//!
//! The Win32 controller, running on a separate thread, observes the
//! version bump on its next timer tick and re-registers the hotkey.

use eframe::egui;

use crate::config::{vk_catalog, vk_label, Config, SharedConfig};

/// Launch the eframe event loop. Blocks until the window is closed.
///
/// Returning from this function causes the whole process to exit (see
/// `main.rs`); the controller thread is daemon-style and shuts down with us.
pub fn run(shared: SharedConfig) -> Result<(), String> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([420.0, 360.0])
            .with_min_inner_size([380.0, 320.0])
            .with_title("Sticky — Options"),
        ..Default::default()
    };

    eframe::run_native(
        "Sticky — Options",
        native_options,
        Box::new(|_cc| Box::new(OptionsApp::new(shared))),
    )
    .map_err(|e| e.to_string())
}

/// UI state.
///
/// We keep an editable `draft` separately from the persisted `SharedConfig`:
/// only when the user clicks **Apply** (or toggles a checkbox / drags a
/// slider that we treat as auto-apply) do we push back. This prevents every
/// intermediate keystroke from re-registering the hotkey.
struct OptionsApp {
    shared: SharedConfig,
    draft: Config,
    last_seen_version: u64,
    status: String,
}

impl OptionsApp {
    fn new(shared: SharedConfig) -> Self {
        let draft = shared.snapshot();
        let last_seen_version = shared.version();
        Self { shared, draft, last_seen_version, status: String::new() }
    }

    /// If another writer (file watcher) updated the config, refresh our
    /// draft so the UI reflects reality.
    fn sync_external_changes(&mut self) {
        let current = self.shared.version();
        if current != self.last_seen_version {
            self.draft = self.shared.snapshot();
            self.last_seen_version = current;
            self.status = "Reloaded from disk".to_string();
        }
    }

    fn apply(&mut self) {
        if self.shared.update_and_persist(self.draft.clone()) {
            self.last_seen_version = self.shared.version();
            self.status = "Applied".to_string();
        } else {
            self.status = "No changes".to_string();
        }
    }

    fn reset_defaults(&mut self) {
        self.draft = Config::default();
    }
}

impl eframe::App for OptionsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.sync_external_changes();

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Sticky — Options");
            ui.add_space(8.0);

            // ----- Hotkey ---------------------------------------------------
            ui.group(|ui| {
                ui.label(egui::RichText::new("Global hotkey").strong());
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.draft.hotkey.mods.ctrl, "Ctrl");
                    ui.checkbox(&mut self.draft.hotkey.mods.alt, "Alt");
                    ui.checkbox(&mut self.draft.hotkey.mods.shift, "Shift");
                    ui.checkbox(&mut self.draft.hotkey.mods.win, "Win");
                });

                ui.horizontal(|ui| {
                    ui.label("Key:");
                    let current_label = vk_label(self.draft.hotkey.vk);
                    egui::ComboBox::from_id_source("vk_combo")
                        .selected_text(current_label)
                        .show_ui(ui, |ui| {
                            for k in vk_catalog() {
                                ui.selectable_value(
                                    &mut self.draft.hotkey.vk,
                                    k.vk,
                                    k.label,
                                );
                            }
                        });
                });

                ui.label(
                    egui::RichText::new(format!(
                        "Preview: {} + {}",
                        self.draft.hotkey.mods.label(),
                        vk_label(self.draft.hotkey.vk)
                    ))
                    .italics(),
                );
            });

            ui.add_space(8.0);

            // ----- Overlay --------------------------------------------------
            ui.group(|ui| {
                ui.label(egui::RichText::new("Overlay border").strong());
                ui.add_space(4.0);

                // Color: egui edits a [u8; 3]; we translate to/from u32.
                let mut rgb = u32_to_rgb(self.draft.overlay.color_rgb);
                ui.horizontal(|ui| {
                    ui.label("Color:");
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        self.draft.overlay.color_rgb = rgb_to_u32(rgb);
                    }
                    ui.label(format!(
                        "#{:02X}{:02X}{:02X}",
                        rgb[0], rgb[1], rgb[2]
                    ));
                });

                ui.horizontal(|ui| {
                    ui.label("Thickness:");
                    ui.add(
                        egui::Slider::new(&mut self.draft.overlay.thickness, 1..=20)
                            .suffix(" px"),
                    );
                });
            });

            ui.add_space(12.0);

            // ----- Actions --------------------------------------------------
            ui.horizontal(|ui| {
                if ui.button("Apply").clicked() {
                    self.apply();
                }
                if ui.button("Reset to defaults").clicked() {
                    self.reset_defaults();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.status.is_empty() {
                        ui.label(egui::RichText::new(&self.status).weak());
                    }
                });
            });

            ui.add_space(8.0);
            ui.separator();
            ui.label(
                egui::RichText::new(format!(
                    "Config file: {}",
                    self.shared.path().display()
                ))
                .small()
                .weak(),
            );
            ui.label(
                egui::RichText::new(
                    "Changes saved to disk on Apply. External edits are picked up live.",
                )
                .small()
                .weak(),
            );
        });

        // Repaint so external updates show up promptly without user input.
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

fn u32_to_rgb(c: u32) -> [u8; 3] {
    [
        ((c >> 16) & 0xFF) as u8,
        ((c >> 8) & 0xFF) as u8,
        (c & 0xFF) as u8,
    ]
}

fn rgb_to_u32(rgb: [u8; 3]) -> u32 {
    ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32)
}
