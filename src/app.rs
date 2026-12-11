use std::collections::HashMap;
use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use parking_lot::Mutex;
use eframe::egui::{self, Color32, Context, Pos2, RichText, Stroke, Ui};

use crate::audio::{
    devices,
    effects::EffectChain,
    engine::{RealtimeAudioEngine, StartConfig},
    level::LevelBuffer,
    spectrum::SpectrumBuffer,
};
use crate::profiles::{
    self, EffectConfig, EffectType, VoiceProfile,
    built_in,
    factory::build_chain,
};
use crate::settings::{self, AppSettings};
use crate::theme::{ThemeChoice, ThemeManager};
use crate::ui::{about_dialog, spectrum_panel::SpectrumPanel};

// ── Grouped profile categories (built-in only) ────────────────────────────────
const PROFILE_GROUPS: &[(&str, usize, usize)] = &[
    ("CLEAN VOICE",       1,  11),
    ("PITCH & CHARACTER", 11, 19),
    ("SPACE & ROOM",      19, 22),
    ("CREATIVE",          22, 27),
];

pub struct App {
    theme: ThemeManager,

    // Devices
    input_devices:    Vec<String>,
    output_devices:   Vec<String>,
    selected_input:   String,
    selected_monitor: String,
    selected_virtual: String,
    monitor_enabled:  bool,
    virtual_enabled:  bool,

    // Engine
    engine:            Option<RealtimeAudioEngine>,
    effect_chain:      Arc<Mutex<EffectChain>>,
    status:            String,
    last_error:        Option<String>,
    audio_sample_rate: u32,

    // Profiles — built-ins first, user profiles appended after index `built_in_count`
    profiles:          Vec<VoiceProfile>,
    built_in_count:    usize,
    selected_profile:  Option<usize>,
    live_effects:      Vec<EffectConfig>,

    // New user profile input
    new_profile_name:  String,

    // Spectrum + level
    spectrum:          SpectrumBuffer,
    spectrum_panel:    SpectrumPanel,
    input_level:       LevelBuffer,
    input_gain:        Arc<AtomicU32>,
    output_volume:     Arc<AtomicU32>,
    monitor_level:     LevelBuffer,
    virtual_level:     LevelBuffer,

    // UI state
    show_about:        bool,
    category_expanded: [bool; 4],
    // Type-to-filter text for each device dropdown — transient, cleared when the popup closes
    input_filter:      String,
    monitor_filter:    String,
    virtual_filter:    String,

    // Settings
    auto_start:        bool,
    pending_auto_start: bool,
    settings_dirty:    bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let saved = settings::load();

        let mut theme = ThemeManager::new();
        theme.choice = saved.theme;
        theme.apply(&cc.egui_ctx);

        let input_devices  = devices::list_input_devices();
        let output_devices = devices::list_output_devices();

        let selected_input = saved.input_device_name
            .filter(|n| input_devices.contains(n))
            .or_else(|| input_devices.first().cloned())
            .unwrap_or_default();

        let selected_monitor = saved.monitor_device_name
            .filter(|n| output_devices.contains(n))
            .or_else(|| output_devices.first().cloned())
            .unwrap_or_default();

        let selected_virtual = saved.virtual_device_name
            .filter(|n| output_devices.contains(n))
            .unwrap_or_default();

        // Combine built-in + user profiles into one Vec
        let built_in_profiles = built_in::all();
        let built_in_count    = built_in_profiles.len();
        let user_profiles     = profiles::load_user_profiles();
        let mut all_profiles  = built_in_profiles;
        all_profiles.extend(user_profiles);

        let selected_profile = saved.last_profile_name
            .as_deref()
            .and_then(|name| all_profiles.iter().position(|p| p.name == name))
            .or(Some(0));

        let live_effects = selected_profile
            .and_then(|i| all_profiles.get(i))
            .map(|p| p.effects.clone())
            .unwrap_or_default();

        let devices_ready = !selected_input.is_empty();
        let pending_auto_start = saved.auto_start && devices_ready;

        let mut app = Self {
            theme,
            input_devices,
            output_devices,
            selected_input,
            selected_monitor,
            selected_virtual,
            monitor_enabled:   saved.monitor_enabled,
            virtual_enabled:   saved.virtual_enabled,
            engine:            None,
            effect_chain:      Arc::new(Mutex::new(EffectChain::default())),
            status:            "Stopped".into(),
            last_error:        None,
            audio_sample_rate: 48_000,
            profiles:          all_profiles,
            built_in_count,
            selected_profile,
            live_effects,
            new_profile_name:  String::new(),
            spectrum:          SpectrumBuffer::new(),
            spectrum_panel:    SpectrumPanel::new(),
            input_level:       LevelBuffer::new(),
            input_gain:        Arc::new(AtomicU32::new(saved.input_gain.to_bits())),
            output_volume:     Arc::new(AtomicU32::new(saved.output_volume.to_bits())),
            monitor_level:     LevelBuffer::new(),
            virtual_level:     LevelBuffer::new(),
            show_about:        false,
            category_expanded: saved.category_expanded,
            input_filter:      String::new(),
            monitor_filter:    String::new(),
            virtual_filter:    String::new(),
            auto_start:        saved.auto_start,
            pending_auto_start,
            settings_dirty:    false,
        };
        app.apply_chain();
        app
    }

    // ── Chain ─────────────────────────────────────────────────────────────────

    fn apply_chain(&mut self) {
        // Build off-lock (allocates effect buffers, e.g. reverb/noise-suppression
        // setup) so the realtime audio callback never blocks on construction —
        // only on the swap itself. Old chain is dropped after the lock is
        // released too, so its teardown can't stall the callback either.
        let new_chain = build_chain(&self.live_effects);
        let old_chain = std::mem::replace(&mut *self.effect_chain.lock(), new_chain);
        drop(old_chain);
    }

    fn select_profile(&mut self, idx: usize) {
        self.selected_profile = Some(idx);
        self.live_effects = self.profiles[idx].effects.clone();
        self.apply_chain();
        self.settings_dirty = true;
    }

    // ── User profiles ─────────────────────────────────────────────────────────

    fn save_current_as_profile(&mut self) {
        let name = self.new_profile_name.trim().to_string();
        if name.is_empty() { return; }

        let profile = VoiceProfile::new(name, self.live_effects.clone());
        self.profiles.push(profile);
        self.new_profile_name.clear();
        self.persist_user_profiles();
    }

    fn reset_profile(&mut self) {
        if let Some(idx) = self.selected_profile {
            self.live_effects = self.profiles[idx].effects.clone();
            self.apply_chain();
        }
    }

    fn update_user_profile(&mut self, relative_idx: usize) {
        let abs = self.built_in_count + relative_idx;
        if abs < self.profiles.len() {
            self.profiles[abs].effects = self.live_effects.clone();
            self.persist_user_profiles();
        }
    }

    fn delete_user_profile(&mut self, relative_idx: usize) {
        let abs = self.built_in_count + relative_idx;
        if abs >= self.profiles.len() { return; }
        if self.selected_profile == Some(abs) {
            self.selected_profile = None;
        } else if let Some(sel) = self.selected_profile {
            if sel > abs { self.selected_profile = Some(sel - 1); }
        }
        self.profiles.remove(abs);
        self.persist_user_profiles();
    }

    fn persist_user_profiles(&self) {
        let user = self.profiles[self.built_in_count..].to_vec();
        profiles::save_user_profiles(&user);
    }

    // ── Transport ─────────────────────────────────────────────────────────────

    fn start_engine(&mut self) {
        let cfg = StartConfig {
            input_name:   self.selected_input.clone(),
            monitor_name: self.monitor_enabled
                .then(|| self.selected_monitor.clone())
                .filter(|s| !s.is_empty()),
            virtual_name: self.virtual_enabled
                .then(|| self.selected_virtual.clone())
                .filter(|s| !s.is_empty()),
            input_gain:   Arc::clone(&self.input_gain),
            output_volume: Arc::clone(&self.output_volume),
            monitor_level: self.monitor_level.clone(),
            virtual_level: self.virtual_level.clone(),
        };
        self.spectrum.clear();
        self.reset_levels();
        match RealtimeAudioEngine::start(
            &cfg,
            Arc::clone(&self.effect_chain),
            self.spectrum.clone(),
            self.input_level.clone(),
        ) {
            Ok(eng) => {
                self.audio_sample_rate = eng.sample_rate;
                self.engine            = Some(eng);
                self.status            = "Running".into();
                self.last_error        = None;
            }
            Err(e) => {
                log::error!("Could not start audio: {e}");
                self.last_error = Some(e);
                self.status     = "Error".into();
            }
        }
    }

    fn stop_engine(&mut self) {
        self.engine = None;
        self.status = "Stopped".into();
        self.reset_levels();
    }

    fn reset_levels(&self) {
        self.input_level.reset();
        self.monitor_level.reset();
        self.virtual_level.reset();
    }

    fn poll_engine_errors(&mut self) {
        if let Some(ref eng) = self.engine {
            if let Some(err) = eng.take_error() {
                log::error!("Audio device error, stopping: {err}");
                self.last_error = Some(err);
                self.engine     = None;
                self.status     = "Error".into();
                self.reset_levels();
            }
        }
    }

    // ── Settings ──────────────────────────────────────────────────────────────

    fn current_settings(&self) -> AppSettings {
        AppSettings {
            input_device_name:   Some(self.selected_input.clone()).filter(|s| !s.is_empty()),
            monitor_device_name: Some(self.selected_monitor.clone()).filter(|s| !s.is_empty()),
            virtual_device_name: Some(self.selected_virtual.clone()).filter(|s| !s.is_empty()),
            monitor_enabled:     self.monitor_enabled,
            virtual_enabled:     self.virtual_enabled,
            last_profile_name:   self.selected_profile.and_then(|i| self.profiles.get(i)).map(|p| p.name.clone()),
            theme:               self.theme.choice,
            category_expanded:   self.category_expanded,
            auto_start:          self.auto_start,
            input_gain:          f32::from_bits(self.input_gain.load(Ordering::Relaxed)),
            output_volume:       f32::from_bits(self.output_volume.load(Ordering::Relaxed)),
        }
    }

    fn reset_to_defaults(&mut self, ctx: &Context) {
        settings::delete();
        self.monitor_enabled  = true;
        self.virtual_enabled  = false;
        self.selected_virtual = String::new();
        self.selected_input   = self.input_devices.first().cloned().unwrap_or_default();
        self.selected_monitor = self.output_devices.first().cloned().unwrap_or_default();
        self.selected_profile = Some(0);
        if let Some(p) = self.profiles.first() { self.live_effects = p.effects.clone(); }
        self.apply_chain();
        self.theme.choice = ThemeChoice::ColdSteel;
        self.theme.apply(ctx);
        self.auto_start = false;
        self.input_gain.store(1.0f32.to_bits(), Ordering::Relaxed);
        self.output_volume.store(1.0f32.to_bits(), Ordering::Relaxed);
        self.stop_engine();
        self.last_error = None;
    }
}

// ── egui::App ─────────────────────────────────────────────────────────────────

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        // Auto-start fires on the first frame so the UI is fully up
        if self.pending_auto_start {
            self.pending_auto_start = false;
            self.start_engine();
        }

        self.poll_engine_errors();

        let sr = self.audio_sample_rate;
        self.spectrum_panel.update(&self.spectrum, sr);

        let mut do_reset = false;
        about_dialog::show(ctx, &mut self.show_about, &mut do_reset);
        if do_reset { self.reset_to_defaults(ctx); }

        show_header(self, ctx);
        show_status_bar(self, ctx);
        show_profile_panel(self, ctx);
        show_device_panel(self, ctx);
        show_effect_panel(self, ctx);

        if self.settings_dirty {
            // Surfaced, not discarded. A save that fails every time otherwise
            // shows up only as settings reverting on the next launch, which
            // reads as "the app forgot" rather than "the app could not write".
            if let Err(e) = settings::save(&self.current_settings()) {
                self.last_error = Some(format!("Settings not saved — {e}"));
            }
            self.settings_dirty = false;
        }
        if self.engine.is_some() {
            ctx.request_repaint();
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Nothing can be shown from here — the window is going away — but the
        // atomic write still guarantees the on-disk file is either the old
        // settings or the new ones, never a truncated mix of both.
        let _ = settings::save(&self.current_settings());
    }
}

// ── Shared helpers ────────────────────────────────────────────────────────────

fn section_header(ui: &mut Ui, label: &str, accent: Color32) {
    ui.add_space(6.0);
    ui.label(RichText::new(label).strong().small().color(accent));
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
        Stroke::new(1.0, accent.linear_multiply(0.30)),
    );
    ui.add_space(6.0);
}

/// Bottom and top of the level meters, in dBFS.
const DB_FLOOR: f32 = -60.0;
const DB_CEIL:  f32 = 0.0;

/// Where an RMS amplitude sits on a meter: 0.0 at [`DB_FLOOR`], 1.0 at full
/// scale, above 1.0 when clipping. Meters used to be linear in amplitude, which
/// put normal speech (around −30 to −20 dBFS) in the first few segments, so the
/// meter barely moved; ears hear in decibels and so do the main app's meters.
/// Back-ported from BS-VChanger-and-ChatBot, `DIVERGENCES.md` #42.
fn db_position(amp: f32) -> f32 {
    if amp.is_nan() || amp <= 0.0 { return 0.0; }
    ((20.0 * amp.log10() - DB_FLOOR) / (DB_CEIL - DB_FLOOR)).max(0.0)
}

/// Segmented horizontal level meter — looks like a real VU meter. `level` is
/// the linear RMS amplitude; it is drawn on a decibel scale.
fn level_meter(ui: &mut Ui, level: f32, width: f32, accent: Color32, track: Color32) {
    let height  = 14.0;
    let n_segs  = 22usize;
    let gap     = 1.5f32;
    let seg_w   = (width - gap * (n_segs - 1) as f32) / n_segs as f32;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());

    let fill_count = (db_position(level).min(1.05) * n_segs as f32) as usize;

    for i in 0..n_segs {
        let x = rect.left() + i as f32 * (seg_w + gap);
        let seg = egui::Rect::from_min_size(Pos2::new(x, rect.top()), egui::vec2(seg_w, height));
        let color = if i < fill_count.min(n_segs) {
            let norm = (i + 1) as f32 / n_segs as f32;
            vu_color(norm, accent)
        } else {
            track
        };
        ui.painter().rect_filled(seg, 2.0, color);
    }

    if level > 1.0 {
        let clip = egui::Rect::from_min_size(
            Pos2::new(rect.right() - seg_w, rect.top()),
            egui::vec2(seg_w, height),
        );
        ui.painter().rect_filled(clip, 2.0, Color32::from_rgb(0xff, 0x20, 0x20));
    }
}

fn vu_color(norm: f32, accent: Color32) -> Color32 {
    let yellow = Color32::from_rgb(0xe8, 0xb8, 0x00);
    let red    = Color32::from_rgb(0xe8, 0x30, 0x30);
    let base = if norm < 0.65 {
        let dim = Color32::from_rgba_unmultiplied(accent.r() / 3, accent.g() / 3, accent.b() / 3, 100);
        lerp_color(dim, accent, norm / 0.65)
    } else if norm < 0.82 {
        lerp_color(accent, yellow, (norm - 0.65) / 0.17)
    } else {
        lerp_color(yellow, red, (norm - 0.82) / 0.18)
    };
    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), lerp_u8(80, 230, norm))
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    Color32::from_rgb(lerp_u8(a.r(), b.r(), t), lerp_u8(a.g(), b.g(), t), lerp_u8(a.b(), b.b(), t))
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    (a as f32 + (b as f32 - a as f32) * t).clamp(0.0, 255.0) as u8
}

// ── Header ────────────────────────────────────────────────────────────────────

fn show_header(app: &mut App, ctx: &Context) {
    let theme = app.theme.current();
    egui::TopBottomPanel::top("header")
        .min_height(46.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(4.0);
                ui.label(RichText::new("BS").size(22.0).strong().color(theme.accent));
                ui.add_space(1.0);
                ui.label(RichText::new("› VCHANGER").size(12.0).color(theme.text_muted));

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(
                        egui::Button::new(RichText::new("?").color(theme.text_muted)).frame(false)
                    ).on_hover_text("Help/About").clicked() {
                        app.show_about = true;
                    }
                    ui.add_space(8.0);
                    let mut choice = app.theme.choice;
                    egui::ComboBox::from_id_salt("theme_combo")
                        .selected_text(choice.label())
                        .width(120.0)
                        .show_ui(ui, |ui| {
                            // Button (not selectable_value): idles in `inactive` visuals with a
                            // border, so hovering doesn't add/remove a box → no bounce.
                            for &t in ThemeChoice::ALL {
                                if ui.add(egui::Button::new(t.label()).selected(t == choice)).clicked() {
                                    choice = t;
                                }
                            }
                        });
                    if choice != app.theme.choice {
                        app.theme.choice = choice;
                        app.theme.apply(ctx);
                        app.settings_dirty = true;
                    }
                    ui.add_space(12.0);
                });
            });
        });
}

fn show_status_bar(app: &App, ctx: &Context) {
    let theme = app.theme.current();
    egui::TopBottomPanel::bottom("status_bar")
        .min_height(22.0)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                if let Some(idx) = app.selected_profile {
                    if let Some(p) = app.profiles.get(idx) {
                        ui.label(RichText::new(&p.name).small().color(theme.text_muted));
                        ui.add(egui::Separator::default().vertical());
                    }
                }
                let (dot_color, status_str) = match app.status.as_str() {
                    "Running" => (
                        Color32::from_rgb(0x40, 0xcc, 0x70),
                        format!("⚫ Running  {}kHz", app.audio_sample_rate / 1000),
                    ),
                    "Error" => (Color32::from_rgb(0xe0, 0x50, 0x50), "✖ Error".to_string()),
                    _       => (Color32::from_rgb(0x44, 0x44, 0x60), "○ Stopped".to_string()),
                };
                ui.label(RichText::new(status_str).small().color(dot_color));
                if let Some(ref err) = app.last_error {
                    ui.add(egui::Separator::default().vertical());
                    ui.label(
                        RichText::new(format!("⚠ {err}"))
                            .small()
                            .color(Color32::from_rgb(0xe0, 0x70, 0x50)),
                    );
                }
            });
        });
}

// ── Left panel: Profile list ──────────────────────────────────────────────────

/// Space reserved for the trailing ×/⬆ icon buttons on user-profile rows, so the
/// name button's width doesn't jump when the dirty-state ⬆ icon appears/disappears.
const PROFILE_ROW_ICON_RESERVE: f32 = 46.0;

/// Inset accent capsule marking the selected profile row.
fn paint_selection_bar(ui: &Ui, rect: egui::Rect, accent: Color32) {
    let inset = 3.0;
    let bar = egui::Rect::from_min_size(
        rect.left_top() + egui::vec2(0.0, inset),
        egui::vec2(3.0, rect.height() - inset * 2.0),
    );
    ui.painter().rect_filled(bar, egui::Rounding::same(1.5), accent);
}

fn show_profile_panel(app: &mut App, ctx: &Context) {
    let theme = app.theme.current();

    egui::SidePanel::left("profiles")
        .min_width(190.0)
        .max_width(260.0)
        .show(ctx, |ui| {
            section_header(ui, "PROFILES", theme.accent);

            egui::ScrollArea::vertical()
                .max_height(ui.available_height() - 70.0)
                .show(ui, |ui| {
                    // ── Passthrough (index 0, no effects) ─────────────────────
                    {
                        let selected = app.selected_profile == Some(0);
                        // Button (not selectable_label): idles in `inactive` visuals with a
                        // border, so hovering doesn't add/remove a box → no bounce.
                        let resp = ui.add(egui::Button::new(
                            RichText::new("Passthrough")
                                .color(if selected { Color32::WHITE } else { theme.text }),
                        ).selected(selected).min_size(egui::vec2(ui.available_width(), 0.0)));
                        if selected {
                            paint_selection_bar(ui, resp.rect, theme.accent);
                        }
                        if resp.clicked() && !selected { app.select_profile(0); }
                    }
                    ui.add_space(4.0);

                    // ── Built-in profiles with collapsible groups ──────────────
                    for (group_idx, &(group_name, start, end)) in PROFILE_GROUPS.iter().enumerate() {
                        if group_idx > 0 { ui.add_space(4.0); }
                        let expanded = app.category_expanded[group_idx];
                        let arrow = if expanded { "⏷" } else { "⏵" };
                        let hdr = ui.add(egui::Button::new(
                            RichText::new(format!("{arrow}  {group_name}"))
                                .color(theme.text_muted).small().strong()
                        ).frame(false));
                        if hdr.clicked() {
                            app.category_expanded[group_idx] = !expanded;
                            app.settings_dirty = true;
                        }
                        if expanded {
                            for i in start..end.min(app.profiles.len()) {
                                let selected = app.selected_profile == Some(i);
                                let name = app.profiles[i].name.clone();
                                let resp = ui.add(egui::Button::new(
                                    RichText::new(format!("  {name}"))
                                        .color(if selected { Color32::WHITE } else { theme.text }),
                                ).selected(selected).min_size(egui::vec2(ui.available_width(), 0.0)));
                                if selected {
                                    paint_selection_bar(ui, resp.rect, theme.accent);
                                }
                                if resp.clicked() && !selected { app.select_profile(i); }
                            }
                        }
                    }

                    // ── User profiles ──────────────────────────────────────────
                    let user_count = app.profiles.len() - app.built_in_count;
                    if user_count > 0 {
                        ui.add_space(6.0);
                        ui.label(RichText::new("MY PROFILES").color(theme.text_muted).small().strong());
                        ui.add_space(2.0);

                        let mut to_delete: Option<usize> = None;
                        let mut to_update: Option<usize> = None;
                        for rel in 0..user_count {
                            let abs = app.built_in_count + rel;
                            let selected = app.selected_profile == Some(abs);
                            let name = app.profiles[abs].name.clone();
                            let is_dirty = selected
                                && app.live_effects != app.profiles[abs].effects;
                            ui.horizontal(|ui| {
                                let name_width = (ui.available_width() - PROFILE_ROW_ICON_RESERVE).max(0.0);
                                let resp = ui.add(egui::Button::new(
                                    RichText::new(format!("  {name}"))
                                        .color(if selected { Color32::WHITE } else { theme.text }),
                                ).selected(selected).min_size(egui::vec2(name_width, 0.0)));
                                if selected {
                                    paint_selection_bar(ui, resp.rect, theme.accent);
                                }
                                if resp.clicked() && !selected { app.select_profile(abs); }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if ui.add(egui::Button::new(
                                        RichText::new("×").color(Color32::from_rgb(0xcc, 0x44, 0x44))
                                    ).frame(false)).clicked() {
                                        to_delete = Some(rel);
                                    }
                                    if is_dirty && ui.add(egui::Button::new(
                                        RichText::new("⬆").color(Color32::from_rgb(0x44, 0xaa, 0x55))
                                    ).frame(false))
                                    .on_hover_text("Save changes to this profile")
                                    .clicked() {
                                        to_update = Some(rel);
                                    }
                                });
                            });
                        }
                        if let Some(rel) = to_delete { app.delete_user_profile(rel); }
                        if let Some(rel) = to_update { app.update_user_profile(rel); }
                    }
                });

            // ── Save current profile ───────────────────────────────────────────
            ui.separator();
            ui.add_space(4.0);
            ui.label(RichText::new("Save current as:").color(theme.text_muted).small());
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut app.new_profile_name)
                    .desired_width(110.0)
                    .hint_text("Profile name…"));
                if ui.add(
                    egui::Button::new(RichText::new("Save").color(Color32::WHITE))
                        .fill(if app.new_profile_name.trim().is_empty() {
                            theme.slider_track
                        } else {
                            theme.selection_bg
                        })
                ).clicked() {
                    app.save_current_as_profile();
                }
            });
            ui.add_space(4.0);
        });
}

// ── Right panel: Devices + Transport ─────────────────────────────────────────

/// Device dropdown with a type-to-filter box pinned at the top of the popup.
///
/// `filter` is transient UI state: it is cleared once the popup closes so a stale
/// needle can't hide every device the next time the dropdown is opened. Matching is
/// case-insensitive substring, which is what makes "cable" find "CABLE Input
/// (VB-Audio Virtual Cable)" without the user typing the vendor suffix.
#[allow(clippy::too_many_arguments)]
fn device_combo(
    ui: &mut Ui,
    id: &str,
    selected: &mut String,
    devices: &[String],
    filter: &mut String,
    width: f32,
    placeholder: &str,
    theme: &crate::theme::AppTheme,
) {
    let label = if selected.is_empty() { placeholder } else { selected.as_str() };

    let popup = egui::ComboBox::from_id_salt(id)
        .selected_text(label)
        .width(width)
        .show_ui(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(filter)
                    .desired_width(width - 16.0)
                    .hint_text("search…"),
            );
            ui.add_space(2.0);

            let needle = filter.trim().to_lowercase();
            let mut shown = 0usize;
            for name in devices {
                if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
                    continue;
                }
                shown += 1;
                ui.selectable_value(selected, name.clone(), name);
            }
            if shown == 0 {
                ui.label(RichText::new("no matching device").color(theme.text_muted).small());
            }
        });

    // `inner` is None on frames where the popup is closed.
    if popup.inner.is_none() && !filter.is_empty() {
        filter.clear();
    }
}

fn show_device_panel(app: &mut App, ctx: &Context) {
    let theme   = app.theme.current();
    let running = app.engine.is_some();

    egui::SidePanel::right("devices")
        .min_width(240.0)
        .max_width(310.0)
        .show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("DEVICES").strong().small().color(theme.accent));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button(RichText::new("↺").color(theme.text_muted)).on_hover_text("Refresh device list").clicked() {
                        app.input_devices  = devices::list_input_devices();
                        app.output_devices = devices::list_output_devices();
                    }
                });
            });
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter().line_segment(
                [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
                Stroke::new(1.0, theme.accent.linear_multiply(0.30)),
            );
            ui.add_space(6.0);

            let snap_input           = app.selected_input.clone();
            let snap_monitor_enabled = app.monitor_enabled;
            let snap_monitor         = app.selected_monitor.clone();
            let snap_virtual_enabled = app.virtual_enabled;
            let snap_virtual         = app.selected_virtual.clone();

            // Input
            ui.label(RichText::new("INPUT").color(theme.text_muted).small().strong());
            device_combo(
                ui,
                "input_dev",
                &mut app.selected_input,
                &app.input_devices,
                &mut app.input_filter,
                210.0,
                "— select —",
                &theme,
            );

            ui.add_space(6.0);

            // Monitor
            ui.label(RichText::new("MONITOR").color(theme.text_muted).small().strong());
            ui.horizontal(|ui| {
                ui.checkbox(&mut app.monitor_enabled, "");
                ui.add_enabled_ui(app.monitor_enabled, |ui| {
                    device_combo(
                        ui,
                        "monitor_dev",
                        &mut app.selected_monitor,
                        &app.output_devices,
                        &mut app.monitor_filter,
                        185.0,
                        "— select —",
                        &theme,
                    );
                });
            });

            ui.add_space(6.0);

            // Virtual
            ui.label(RichText::new("VIRTUAL OUTPUT").color(theme.text_muted).small().strong());
            ui.horizontal(|ui| {
                ui.checkbox(&mut app.virtual_enabled, "");
                ui.add_enabled_ui(app.virtual_enabled, |ui| {
                    device_combo(
                        ui,
                        "virtual_dev",
                        &mut app.selected_virtual,
                        &app.output_devices,
                        &mut app.virtual_filter,
                        185.0,
                        "— select —",
                        &theme,
                    );
                });
            });

            let device_changed = app.selected_input   != snap_input
                || app.monitor_enabled != snap_monitor_enabled
                || app.selected_monitor != snap_monitor
                || app.virtual_enabled  != snap_virtual_enabled
                || app.selected_virtual != snap_virtual;
            if device_changed {
                app.settings_dirty = true;
                if app.engine.is_some() {
                    app.stop_engine();
                    app.start_engine();
                }
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(8.0);

            // Mic volume
            let mut gain = f32::from_bits(app.input_gain.load(Ordering::Relaxed));
            let prev_gain = gain;
            ui.horizontal(|ui| {
                ui.label(RichText::new("MIC VOLUME").color(theme.text_muted).small().strong());
                if gain != 1.0 && ui.add(
                    egui::Button::new(RichText::new("↺").small().color(theme.text_muted))
                        .frame(false)
                ).on_hover_text("Reset to 1.00×").clicked() {
                    gain = 1.0;
                }
            });
            ui.add(egui::Slider::new(&mut gain, 0.0f32..=4.0f32)
                .text("×")
                .fixed_decimals(2)
                .clamping(egui::SliderClamping::Always));
            if gain != prev_gain {
                app.input_gain.store(gain.to_bits(), Ordering::Relaxed);
                app.settings_dirty = true;
            }

            ui.add_space(8.0);
            ui.label(RichText::new("INPUT LEVEL").color(theme.text_muted).small().strong());
            level_meter(ui, app.input_level.get(), 210.0, theme.accent, theme.slider_track);

            ui.add_space(10.0);

            // Output volume — after the effects, on both outputs
            let mut vol = f32::from_bits(app.output_volume.load(Ordering::Relaxed));
            let prev_vol = vol;
            ui.horizontal(|ui| {
                ui.label(RichText::new("OUTPUT VOLUME").color(theme.text_muted).small().strong());
                if vol != 1.0 && ui.add(
                    egui::Button::new(RichText::new("↺").small().color(theme.text_muted))
                        .frame(false)
                ).on_hover_text("Reset to 1.00×").clicked() {
                    vol = 1.0;
                }
            });
            ui.add(egui::Slider::new(&mut vol, 0.0f32..=2.0f32)
                .text("×")
                .fixed_decimals(2)
                .clamping(egui::SliderClamping::Always))
                .on_hover_text("How loud your changed voice is in your headphones and on the virtual mic");
            if vol != prev_vol {
                app.output_volume.store(vol.to_bits(), Ordering::Relaxed);
                app.settings_dirty = true;
            }

            if app.monitor_enabled {
                ui.add_space(8.0);
                ui.label(RichText::new("MONITOR LEVEL").color(theme.text_muted).small().strong());
                level_meter(ui, app.monitor_level.get(), 210.0, theme.accent, theme.slider_track);
            }
            if app.virtual_enabled {
                ui.add_space(8.0);
                ui.label(RichText::new("VIRTUAL MIC LEVEL").color(theme.text_muted).small().strong());
                level_meter(ui, app.virtual_level.get(), 210.0, theme.accent, theme.slider_track);
            }

            ui.add_space(12.0);

            // Start / Stop — big, prominent button
            let (btn_label, btn_color) = if running {
                ("■  STOP",  Color32::from_rgb(0xaa, 0x28, 0x28))
            } else {
                ("▶  START", Color32::from_rgb(0x1e, 0x80, 0x3e))
            };
            let btn_resp = ui.add(
                egui::Button::new(RichText::new(btn_label).strong().size(15.0).color(Color32::WHITE))
                    .fill(btn_color)
                    .min_size(egui::vec2(210.0, 44.0)),
            );
            if btn_resp.clicked() {
                if running { app.stop_engine(); } else { app.start_engine(); }
            }
            // Animated glow ring when running
            if running {
                let t     = ctx.input(|i| i.time) as f32;
                let pulse = (t * PI * 1.5).sin() * 0.5 + 0.5;
                let alpha = (45.0 + pulse * 110.0) as u8;
                ui.painter().rect_stroke(
                    btn_resp.rect.expand(3.0),
                    6.0,
                    egui::Stroke::new(2.0, Color32::from_rgba_unmultiplied(
                        theme.accent.r(), theme.accent.g(), theme.accent.b(), alpha,
                    )),
                );
            }

            ui.add_space(10.0);
            ui.separator();
            ui.add_space(4.0);

            let prev_auto = app.auto_start;
            ui.checkbox(&mut app.auto_start, "Start automatically on launch");
            if app.auto_start != prev_auto { app.settings_dirty = true; }
        });
}

// ── Center panel: Spectrum + Effect chain ────────────────────────────────────

fn show_effect_panel(app: &mut App, ctx: &Context) {
    let theme  = app.theme.current();
    let accent = theme.accent;
    let active = app.engine.is_some();

    egui::CentralPanel::default().show(ctx, |ui| {
        // Spectrum — taller to show bars + reflection zone
        let spec_height = (ui.available_height() * 0.46).clamp(180.0, 320.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), spec_height), |ui| {
            app.spectrum_panel.show(ui, theme.selection_bg, active);
        });

        // ── Effect chain header with optional Reset button ────────────────────
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("EFFECT CHAIN").strong().small().color(theme.accent));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(idx) = app.selected_profile {
                    let is_dirty = app.live_effects != app.profiles[idx].effects;
                    if is_dirty && ui.add(
                        egui::Button::new(RichText::new("Reset").color(Color32::WHITE).small())
                            .fill(Color32::from_rgb(0x88, 0x44, 0x22))
                    ).on_hover_text("Discard changes and reload profile defaults").clicked() {
                        app.reset_profile();
                    }
                }
            });
        });
        {
            let (rect, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 1.0), egui::Sense::hover()
            );
            ui.painter().line_segment(
                [Pos2::new(rect.left(), rect.center().y), Pos2::new(rect.right(), rect.center().y)],
                Stroke::new(1.0, theme.accent.linear_multiply(0.30)),
            );
        }
        ui.add_space(6.0);

        if app.live_effects.is_empty() {
            ui.centered_and_justified(|ui| {
                let msg = if app.selected_profile == Some(0) {
                    "Passthrough — audio is unmodified"
                } else {
                    "No effects in this profile"
                };
                ui.label(RichText::new(msg).color(theme.text_muted));
            });
            return;
        }

        let mut chain_dirty = false;

        egui::ScrollArea::vertical().show(ui, |ui| {
            for idx in 0..app.live_effects.len() {
                let enabled     = app.live_effects[idx].enabled;
                let effect_type = app.live_effects[idx].effect_type;
                let label       = effect_display_name(effect_type);
                let summary     = effect_summary(effect_type, &app.live_effects[idx].params);

                // Card: subtle accent tint when enabled, dark when disabled
                let card_fill = if enabled {
                    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 9)
                } else {
                    Color32::from_rgb(0x0f, 0x0f, 0x15)
                };

                egui::Frame::none()
                    .fill(card_fill)
                    .rounding(egui::Rounding::same(4.0))
                    .inner_margin(egui::Margin::same(4.0))
                    .show(ui, |ui| {
                        let cfg = &mut app.live_effects[idx];
                        let id  = egui::Id::new(("fx", idx));
                        egui::collapsing_header::CollapsingState::load_with_default_open(ctx, id, false)
                            .show_header(ui, |ui| {
                                // LED indicator dot
                                let (led_r, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 12.0), egui::Sense::hover()
                                );
                                if cfg.enabled {
                                    ui.painter().circle_filled(
                                        led_r.center(), 6.5,
                                        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 38),
                                    );
                                }
                                ui.painter().circle_filled(
                                    led_r.center(), 4.0,
                                    if cfg.enabled { accent } else { Color32::from_rgb(0x26, 0x26, 0x30) },
                                );

                                let prev      = cfg.enabled;
                                let text_col  = if prev { theme.text } else { theme.text_muted };
                                ui.checkbox(
                                    &mut cfg.enabled,
                                    RichText::new(label).strong().color(text_col),
                                );
                                if cfg.enabled != prev { chain_dirty = true; }

                                if !summary.is_empty() {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        ui.label(RichText::new(&summary).color(theme.text_muted).small());
                                    });
                                }
                            })
                            .body(|ui| {
                                if effect_params_ui(ui, cfg.effect_type, &mut cfg.params) {
                                    chain_dirty = true;
                                }
                            });
                    });

                ui.add_space(2.0);
            }
        });

        if chain_dirty { app.apply_chain(); }
    });
}

// ── Effect metadata ───────────────────────────────────────────────────────────

fn effect_display_name(t: EffectType) -> &'static str {
    match t {
        EffectType::Gain             => "Gain",
        EffectType::CleanMic         => "Clean Mic",
        EffectType::NoiseSuppression => "Noise Suppression",
        EffectType::PitchShift       => "Pitch Shift",
        EffectType::BandpassFilter   => "Bandpass Filter",
        EffectType::Compressor       => "Compressor",
        EffectType::DeEsser          => "De-Esser",
        EffectType::Echo             => "Echo",
        EffectType::Reverb           => "Reverb",
        EffectType::Chorus           => "Chorus",
        EffectType::Flanger          => "Flanger",
        EffectType::Tremolo          => "Tremolo",
        EffectType::Vibrato          => "Vibrato",
        EffectType::Distortion       => "Distortion",
        EffectType::LoFi             => "Lo-Fi",
        EffectType::RingMod          => "Ring Mod",
        EffectType::Robot            => "Robot",
    }
}

/// One-line summary of key params shown in the collapsed effect header.
fn effect_summary(t: EffectType, params: &HashMap<String, f64>) -> String {
    let p = |key: &str, default: f64| -> f64 { *params.get(key).unwrap_or(&default) };

    match t {
        EffectType::Gain =>
            format!("{:.2}×", p("gain", 1.0)),
        EffectType::NoiseSuppression => {
            let thr = p("threshold", 0.0);
            if thr > 0.001 {
                format!("{:.0}%  gate {:.0}%", p("strength", 1.0) * 100.0, thr * 100.0)
            } else {
                format!("{:.0}%", p("strength", 1.0) * 100.0)
            }
        }
        EffectType::PitchShift => {
            let st = p("semitones", 0.0);
            if st >= 0.0 { format!("+{st:.1} st") } else { format!("{st:.1} st") }
        }
        EffectType::BandpassFilter =>
            format!("{:.0} Hz", p("center_freq", 2000.0)),
        EffectType::Compressor =>
            format!("{:.0}:{:.0}  thr {:.2}", 1, p("ratio", 4.0) as u32, p("threshold", 0.5)),
        EffectType::DeEsser =>
            format!("thr {:.2}", p("threshold", 0.3)),
        EffectType::Echo =>
            format!("{:.2}s  fb {:.2}", p("delay_secs", 0.3), p("feedback", 0.3)),
        EffectType::Reverb =>
            format!("room {:.2}  wet {:.2}", p("room_size", 0.5), p("wet", 0.3)),
        EffectType::Chorus | EffectType::Flanger =>
            format!("{:.1} Hz  wet {:.2}", p("rate", 1.5), p("wet", 0.5)),
        EffectType::Tremolo | EffectType::Vibrato =>
            format!("{:.1} Hz", p("rate", 5.0)),
        EffectType::Distortion =>
            format!("drive {:.1}", p("drive", 2.0)),
        EffectType::LoFi =>
            format!("{:.0}-bit", p("bit_depth", 8.0)),
        EffectType::RingMod =>
            format!("{:.0} Hz", p("carrier_freq", 200.0)),
        EffectType::Robot =>
            format!("{:.0} Hz", p("pitch_hz", 100.0)),
        EffectType::CleanMic =>
            format!("{:.0} Hz", p("cutoff_hz", 20.0)),
    }
}

fn effect_params_ui(ui: &mut Ui, t: EffectType, params: &mut HashMap<String, f64>) -> bool {
    let mut changed = false;

    macro_rules! slider {
        ($label:expr, $key:expr, $lo:expr, $hi:expr, $default:expr) => {{
            // Read without inserting: or_insert would mutate live_effects just by
            // rendering the sliders, spuriously marking the profile dirty.
            let mut v = params.get($key).copied().unwrap_or($default) as f32;
            if ui.add(egui::Slider::new(&mut v, ($lo as f32)..=($hi as f32)).text($label)).changed() {
                params.insert($key.into(), v as f64);
                changed = true;
            }
        }};
    }

    match t {
        EffectType::CleanMic =>
            { slider!("Cutoff Hz", "cutoff_hz", 20.0, 400.0, 20.0); }

        EffectType::NoiseSuppression => {
            slider!("Strength",       "strength",  0.0, 1.0, 1.0);
            slider!("Gate Threshold", "threshold", 0.0, 1.0, 0.0);
        }

        EffectType::Gain =>
            { slider!("Gain", "gain", 0.0, 4.0, 1.0); }

        EffectType::PitchShift =>
            { slider!("Semitones", "semitones", -12.0, 12.0, 0.0); }

        EffectType::BandpassFilter => {
            slider!("Center Hz", "center_freq", 200.0, 8000.0, 2000.0);
            slider!("Q",         "q",           0.1,   10.0,   1.0);
        }
        EffectType::Compressor => {
            slider!("Threshold",   "threshold", 0.05, 1.0,  0.5);
            slider!("Ratio",       "ratio",     1.0,  20.0, 4.0);
            slider!("Attack (s)",  "attack",    0.001,0.1,  0.005);
            slider!("Release (s)", "release",   0.01, 1.0,  0.1);
        }
        EffectType::DeEsser => {
            slider!("Threshold", "threshold", 0.05, 1.0, 0.3);
            slider!("Reduction", "reduction", 0.0,  1.0, 0.3);
        }
        EffectType::Echo => {
            slider!("Delay (s)", "delay_secs", 0.05, 2.0,  0.3);
            slider!("Feedback",  "feedback",   0.0,  0.95, 0.3);
            slider!("Wet",       "wet",        0.0,  1.0,  0.5);
        }
        EffectType::Reverb => {
            slider!("Room Size", "room_size", 0.0, 1.0, 0.5);
            slider!("Wet",       "wet",       0.0, 1.0, 0.3);
        }
        EffectType::Chorus => {
            slider!("Rate (Hz)", "rate",  0.1,   8.0,  1.5);
            slider!("Depth",     "depth", 0.001, 0.02, 0.003);
            slider!("Wet",       "wet",   0.0,   1.0,  0.5);
        }
        EffectType::Flanger => {
            slider!("Rate (Hz)", "rate",     0.1,   5.0,  0.5);
            slider!("Depth (s)", "depth",    0.001, 0.01, 0.005);
            slider!("Feedback",  "feedback", 0.0,   0.95, 0.5);
            slider!("Wet",       "wet",      0.0,   1.0,  0.5);
        }
        EffectType::Tremolo => {
            slider!("Rate (Hz)", "rate",  0.5, 20.0, 5.0);
            slider!("Depth",     "depth", 0.0,  1.0, 0.7);
        }
        EffectType::Vibrato => {
            slider!("Rate (Hz)", "rate",  0.5, 20.0,  5.0);
            slider!("Depth (s)", "depth", 0.001, 0.01, 0.003);
        }
        EffectType::Distortion => {
            slider!("Drive",     "drive",     1.0, 10.0, 2.0);
            slider!("Hard Clip", "hard_clip", 0.0,  1.0, 0.0);
        }
        EffectType::LoFi => {
            slider!("Bit Depth",  "bit_depth",  4.0, 16.0, 8.0);
            slider!("Downsample", "downsample", 1.0,  8.0, 2.0);
        }
        EffectType::RingMod =>
            { slider!("Carrier Hz", "carrier_freq", 20.0, 2000.0, 200.0); }
        EffectType::Robot =>
            { slider!("Pitch Hz", "pitch_hz", 50.0, 500.0, 100.0); }
    }

    changed
}

// Moved here from mid-file so that `clippy::items_after_test_module` passes and
// the whole repo can be gated at `-D warnings`. Pure relocation, no test changed.
#[cfg(test)]
mod tests {
    use super::*;

    /// Every built-in profile after Passthrough must fall in exactly one UI
    /// group, with no gaps — otherwise profiles silently vanish from the list.
    #[test]
    fn profile_groups_cover_all_built_ins() {
        let count = built_in::all().len();
        let mut expected_start = 1; // index 0 is Passthrough, rendered separately
        for &(name, start, end) in PROFILE_GROUPS {
            assert_eq!(start, expected_start, "group '{name}' leaves a gap or overlaps");
            assert!(end > start, "group '{name}' is empty");
            expected_start = end;
        }
        assert_eq!(expected_start, count, "groups must end exactly at the built-in count");
    }

    #[test]
    fn meters_use_a_decibel_scale() {
        assert_eq!(db_position(1.0), 1.0, "full scale fills the meter");
        assert!((db_position(0.001) - 0.0).abs() < 1e-6, "-60 dBFS is the bottom");
        assert!((db_position(0.0316) - 0.5).abs() < 0.01, "-30 dBFS, normal speech, sits mid-meter");
        assert!(db_position(2.0) > 1.0, "clipping goes past the end");
        assert_eq!(db_position(0.0), 0.0);
        assert_eq!(db_position(1e-9), 0.0, "below the floor stays at zero, never negative");
        assert_eq!(db_position(f32::NAN), 0.0);
    }
}
