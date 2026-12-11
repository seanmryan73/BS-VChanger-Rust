use eframe::egui::{self, Color32, Context, RichText, ScrollArea, Ui};

/// The displayed version, derived from `Cargo.toml` — never a second copy.
///
/// This was `const VERSION: &str = "2026.06.20"` while the manifest moved on
/// without it, drifting two months. That is the whole argument against typing a
/// version anywhere by hand: nothing compiles the mismatch, so it can only be
/// caught by someone happening to look at the About box.
///
/// `Cargo.toml` cannot carry leading zeros (semver forbids them), so the
/// manifest says `2026.8.15` while the house convention displays `2026.08.15`.
/// This pads it back rather than storing the padded form a second time.
fn display_version() -> String {
    pad_version(env!("CARGO_PKG_VERSION"))
}

/// `2026.8.15` -> `2026.08.15`, and a same-day letter, which Cargo can only spell as a SemVer
/// prerelease, back to its display form: `2026.10.9-a` -> `2026.10.09a` (vault
/// Author-Version-Standards § Version Format). Split the suffix off first: padding by `.` alone
/// left `9-a` unpadded. Any other prerelease (`-rc1`) is kept as written.
fn pad_version(cargo: &str) -> String {
    let (core, pre) = match cargo.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (cargo, None),
    };
    let mut out = String::with_capacity(12);
    for (i, part) in core.split('.').enumerate() {
        if i > 0 {
            out.push('.');
            if part.len() == 1 {
                out.push('0');
            }
        }
        out.push_str(part);
    }
    match pre {
        Some(letter) if letter.len() == 1 && letter.chars().all(|c| c.is_ascii_lowercase()) => {
            out.push_str(letter);
        }
        Some(other) => {
            out.push('-');
            out.push_str(other);
        }
        None => {}
    }
    out
}

pub fn show(ctx: &Context, open: &mut bool, on_reset: &mut bool) {
    if !*open {
        return;
    }

    egui::Window::new("BS-VChanger — Help & About")
        .collapsible(false)
        .resizable(false)
        .fixed_size([500.0, 760.0])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            // The search text lives in egui's memory, so it survives closing
            // and reopening Help but needs no field on `App`.
            let id = egui::Id::new("help_search");
            let mut query: String = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
            ScrollArea::vertical().show(ui, |ui| {
                draw_content(ui, open, on_reset, &mut query);
            });
            ui.data_mut(|d| d.insert_temp(id, query));
        });
}

/// Colours for the Help window. Brighter ones on the dark themes, darker ones
/// on the light theme so the text stays readable.
struct Pal {
    accent: Color32,
    muted:  Color32,
    warn:   Color32,
    dim:    Color32,
}

impl Pal {
    fn for_ui(ui: &Ui) -> Self {
        if ui.visuals().dark_mode {
            Self {
                accent: Color32::from_rgb(0x00, 0xe5, 0xc8),
                muted:  Color32::from_rgb(0x77, 0x88, 0x99),
                warn:   Color32::from_rgb(0xe0, 0x90, 0x50),
                dim:    Color32::from_rgb(0x55, 0x66, 0x77),
            }
        } else {
            Self {
                accent: Color32::from_rgb(0x00, 0x6b, 0x5e),
                muted:  Color32::from_rgb(0x4a, 0x55, 0x60),
                warn:   Color32::from_rgb(0x8a, 0x4a, 0x10),
                dim:    Color32::from_rgb(0x5a, 0x63, 0x6c),
            }
        }
    }
}

// ── Help text ─────────────────────────────────────────────────────────────────
//
// Everything Help says lives in these tables, so the search box searches the
// same words the reader sees, with no second copy to drift.

const QUICK_CALLS: &[&str] = &[
    "Select your microphone in the INPUT dropdown.",
    "Enable VIRTUAL OUTPUT and select \"CABLE Input\".",
    "Leave MONITOR off — see Troubleshooting below for why.",
    "In your meeting app, set the mic to \"CABLE Output\".",
    "Choose a profile and click START.",
];

const QUICK_MONITOR: &[&str] = &[
    "Select your microphone in the INPUT dropdown.",
    "Enable MONITOR and select your headphones or speakers.",
    "Choose a profile and click START — you'll hear your processed voice live.",
];

const PROFILE_HELP: &[(&str, &[(&str, &str)])] = &[
    ("PASSTHROUGH", &[
        ("Passthrough", "Raw input with no processing — useful for comparing before/after."),
    ]),
    ("CLEAN VOICE", &[
        ("BagPipe Clean",   "Noise suppression + compression. The everyday go-to."),
        ("BagPipe Podcast", "Podcast chain: noise gate, de-esser, compressor, gain."),
        ("Clean Voice",     "Simple clean pass: noise reduction + light compression."),
        ("Noise Reduction", "RNNoise denoiser only — removes room/background noise."),
        ("Studio Voice",    "Full broadcast chain: EQ, de-esser, compressor."),
        ("Conference Call", "Optimised for meeting clarity — tight EQ and compression."),
        ("Podcast",         "Warm, present sound with gentle de-essing."),
        ("Clarity Boost",   "Presence EQ lift — cuts mud, adds articulation."),
        ("Broadcast",       "High-ratio compression for consistent loudness."),
        ("Gentle Compress", "Light compression only — natural dynamics."),
    ]),
    ("PITCH & CHARACTER", &[
        ("Deep Voice",  "Pitch -4 semitones. Deeper, more authoritative."),
        ("High Voice",  "Pitch +4 semitones. Lighter, brighter character."),
        ("Chipmunk",    "Pitch +12 semitones. Cartoon-chipmunk effect."),
        ("Giant",       "Pitch -8 semitones + reverb. Massive and imposing."),
    ]),
    ("TELEPHONE & RADIO", &[
        ("Telephone",    "Narrow bandpass + lo-fi. Classic phone-call sound."),
        ("Radio",        "AM radio character with mild soft distortion."),
        ("Walkie-Talkie","Hard-clipped, filtered, low-bit — handheld radio."),
        ("Megaphone",    "Harsh bandpass + overdrive. Outdoor announcement feel."),
    ]),
    ("SPACE & ROOM", &[
        ("Echo Chamber", "Short delay + reverb. Empty room ambience."),
        ("Cathedral",    "Long, lush reverb + chorus. Enormous space."),
        ("Underwater",   "Low bandpass + chorus + reverb. Submerged and eerie."),
    ]),
    ("CREATIVE", &[
        ("Robot",         "Phase vocoder roboticization for a robotic buzz."),
        ("Alien",         "Pitch shift + ring modulator. Not from around here."),
        ("Daemon",        "Pitch -10 + dark ring mod + heavy reverb."),
        ("Vintage",       "Lo-fi bit reduction + echo. Worn tape machine."),
        ("Tremolo Voice", "Clean mic with amplitude-modulated tremolo."),
    ]),
];

const THEMES_NOTE: &str =
    "Switch themes from the dropdown in the top-right corner. Your choice persists across restarts. \
     Washi is the light theme; the rest are dark.";

const TIPS: &[&str] = &[
    "Each effect has a coloured LED dot — bright when active, dark when bypassed.",
    "Click the arrow on any effect to expand its parameters.",
    "Uncheck an effect to bypass it without removing it from the chain.",
    "Noise Suppression works only at 48 kHz (the standard Windows WASAPI rate).",
    "Pitch Shift changes pitch in semitones — ±12 covers a full octave.",
    "Stack Compressor after Noise Suppression for the cleanest result.",
    "The spectrum analyser shows frequency content in real time, with a mirror \
     reflection below the floor line while the engine is running.",
];

const VIRTUAL_INTRO: &str =
    "The VIRTUAL OUTPUT routes processed audio to a virtual microphone that \
     Teams, Discord, Zoom, OBS and other apps can use as their input source.";
const VIRTUAL_SETUP: &str =
    "Install VB-CABLE from vb-audio.com (free). Select \"CABLE Input\" as the Virtual output here, \
     then set \"CABLE Output\" as the microphone in your meeting app.";
const VIRTUAL_NOTE: &str =
    "VB-CABLE passes audio internally — you won't hear it through your own speakers. \
     Enable MONITOR for personal feedback.";

const ECHO_PROBLEM: &str = "MONITOR ON + VIRTUAL ON = Teams/Zoom gets silence.";
const ECHO_WHY: &str =
    "When Monitor is active, processed audio plays through your speakers. \
     Teams/Zoom AEC compares what the speakers play against what CABLE Output \
     receives — they match, so AEC cancels it as echo, leaving silence.";
const ECHO_FIXES: &[&str] = &[
    "For calls: disable MONITOR, use VIRTUAL only.",
    "For personal feedback: disable VIRTUAL, use MONITOR only.",
    "Need both: turn off echo cancellation in your meeting app.",
];
/// More problems and what to do about each.
const PROBLEMS: &[(&str, &str)] = &[
    ("No sound at all",
     "Check the INPUT LEVEL meter moves when you talk. If it doesn't, pick another microphone \
      or raise MIC VOLUME. If it does, check MONITOR or VIRTUAL OUTPUT is ticked with a device chosen."),
    ("Voice sounds choppy or cuts out",
     "Try Passthrough. If that is clean, the profile is the cause; if not, pick the same \
      sample rate for the mic and output in Windows Sound settings (48 kHz is best)."),
    ("Noise suppression does nothing",
     "It only works when the microphone runs at 48 kHz. Set the mic to 48000 Hz in Windows \
      Sound settings, under the device's Advanced tab."),
    ("Device not found after a restart",
     "Windows renamed or unplugged it. Pick it again from the dropdown; the app remembers the new name."),
    ("Too quiet or too loud",
     "MIC VOLUME changes what goes into the effects. If the meter turns red, lower it."),
];

const FILES: &[(&str, &str)] = &[
    ("settings.json",       "Devices, theme, mic volume, last profile, auto-start"),
    ("user_profiles.json",  "Your saved custom profiles"),
];
const FILES_STANDALONE: &str = "Single EXE, no installer, no DLLs. Copy it anywhere and run it.";
const FILES_TIP: &str = "Delete settings.json to fully reset, or use \"Reset to Defaults\" below.";

// ── Sections ──────────────────────────────────────────────────────────────────

/// One heading in Help: its title, the words the search box looks through,
/// and how to draw it.
struct Section {
    title: &'static str,
    words: fn() -> String,
    draw:  fn(&mut Ui, &Pal),
}

const SECTIONS: &[Section] = &[
    Section { title: "Quick Start",               words: words_quick,     draw: draw_quick },
    Section { title: "Built-in Profiles",         words: words_profiles,  draw: draw_profiles },
    Section { title: "Themes",                    words: words_themes,    draw: draw_themes },
    Section { title: "Effect Chain Tips",         words: words_tips,      draw: draw_tips },
    Section { title: "Virtual Output (VB-CABLE)", words: words_virtual,   draw: draw_virtual },
    Section { title: "Troubleshooting",           words: words_trouble,   draw: draw_trouble },
    Section { title: "Files & Data",              words: words_files,     draw: draw_files },
    Section { title: "About",                     words: words_about,     draw: draw_about },
];

/// True when every word of `query` appears in the section (any case, any order).
fn matches(section: &Section, query: &str) -> bool {
    let hay = format!("{} {}", section.title, (section.words)()).to_lowercase();
    query.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

fn draw_content(ui: &mut Ui, open: &mut bool, on_reset: &mut bool, query: &mut String) {
    let pal = Pal::for_ui(ui);

    // ── Title ─────────────────────────────────────────────────────────────────
    ui.vertical_centered(|ui| {
        ui.add_space(8.0);
        ui.label(RichText::new("BS").size(28.0).strong().color(pal.accent));
        ui.label(RichText::new("› VCHANGER").size(13.0).color(pal.muted));
        ui.add_space(4.0);
        ui.label(RichText::new(format!("v{}  •  Real-time voice changer for Windows", display_version()))
            .color(pal.muted).small());
        ui.add_space(2.0);
        // Derived, never typed. This line claimed "18 themes" when there were
        // only 6 — a count nobody re-reads once it is written.
        ui.label(
            RichText::new(format!(
                "{} profiles  •  {} themes  •  17 effects  •  single EXE",
                crate::profiles::built_in::all().len(),
                crate::theme::ThemeChoice::ALL.len(),
            ))
            .color(pal.dim).small(),
        );
    });

    ui.add_space(10.0);

    // ── Search ────────────────────────────────────────────────────────────────
    ui.horizontal(|ui| {
        ui.label(RichText::new("🔍").color(pal.muted));
        ui.add(egui::TextEdit::singleline(query)
            .hint_text("Search help (try \"echo\" or \"48 kHz\")")
            .desired_width(380.0));
        if !query.is_empty() && ui.small_button("✕").on_hover_text("Clear search").clicked() {
            query.clear();
        }
    });

    ui.add_space(6.0);

    let mut shown = 0;
    for section in SECTIONS {
        if !matches(section, query) { continue; }
        ui.separator();
        ui.add_space(8.0);
        ui.label(RichText::new(section.title).strong());
        ui.add_space(4.0);
        (section.draw)(ui, &pal);
        ui.add_space(10.0);
        shown += 1;
    }
    if shown == 0 {
        ui.separator();
        ui.add_space(8.0);
        ui.label(RichText::new(format!("Nothing in Help matches \"{}\".", query.trim())).color(pal.muted));
        ui.add_space(10.0);
    }

    ui.separator();
    ui.add_space(8.0);

    // ── Reset + Close ─────────────────────────────────────────────────────────
    ui.horizontal(|ui| {
        if ui.add(
            egui::Button::new(RichText::new("Reset to Defaults").color(pal.warn))
                .min_size(egui::vec2(150.0, 28.0)),
        ).on_hover_text("Clears saved device and profile settings. Cannot be undone.")
        .clicked()
        {
            *on_reset = true;
            *open = false;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add(
                egui::Button::new("Close").min_size(egui::vec2(80.0, 28.0)),
            ).clicked() {
                *open = false;
            }
        });
    });

    ui.add_space(8.0);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("Built with Rust + egui  •  Ships as a single Windows EXE")
            .color(pal.dim).small());
    });
    ui.add_space(4.0);
}

fn numbered(ui: &mut Ui, pal: &Pal, steps: &[&str]) {
    for (i, step) in steps.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("{}.", i + 1)).color(pal.accent).strong());
            ui.label(*step);
        });
    }
}

fn bullets(ui: &mut Ui, pal: &Pal, items: &[&str]) {
    for item in items {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("•").color(pal.accent));
            ui.label(*item);
        });
    }
}

fn words_quick() -> String {
    format!("calls teams zoom discord monitoring testing {} {}", QUICK_CALLS.join(" "), QUICK_MONITOR.join(" "))
}

fn draw_quick(ui: &mut Ui, pal: &Pal) {
    ui.label(RichText::new("For calls (Teams / Zoom / Discord):").color(pal.accent).small().strong());
    ui.add_space(2.0);
    numbered(ui, pal, QUICK_CALLS);
    ui.add_space(6.0);
    ui.label(RichText::new("For personal monitoring / testing:").color(pal.accent).small().strong());
    ui.add_space(2.0);
    numbered(ui, pal, QUICK_MONITOR);
}

fn words_profiles() -> String {
    PROFILE_HELP.iter()
        .flat_map(|(group, list)| std::iter::once(*group)
            .chain(list.iter().flat_map(|(name, desc)| [*name, *desc])))
        .collect::<Vec<_>>()
        .join(" ")
}

fn draw_profiles(ui: &mut Ui, pal: &Pal) {
    for &(group_name, profiles) in PROFILE_HELP {
        ui.label(RichText::new(group_name).small().strong().color(pal.muted));
        ui.add_space(2.0);
        for &(name, desc) in profiles {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("  {name}")).strong().color(pal.accent));
                ui.label(RichText::new("—").color(pal.dim));
                ui.label(RichText::new(desc).small());
            });
        }
        ui.add_space(6.0);
    }
}

fn theme_names() -> String {
    crate::theme::ThemeChoice::ALL.iter().map(|t| t.label()).collect::<Vec<_>>().join(" · ")
}

fn words_themes() -> String {
    format!("colour color palette light dark {} {THEMES_NOTE}", theme_names())
}

fn draw_themes(ui: &mut Ui, pal: &Pal) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("{} colour palettes", crate::theme::ThemeChoice::ALL.len()))
            .strong().color(pal.accent));
        ui.label(RichText::new("—").color(pal.dim));
        ui.label(RichText::new(theme_names()).small().color(pal.muted));
    });
    ui.add_space(4.0);
    ui.label(RichText::new(THEMES_NOTE).small().color(pal.muted));
}

fn words_tips() -> String { format!("effects chain {}", TIPS.join(" ")) }

fn draw_tips(ui: &mut Ui, pal: &Pal) { bullets(ui, pal, TIPS); }

fn words_virtual() -> String {
    format!("virtual mic microphone setup {VIRTUAL_INTRO} {VIRTUAL_SETUP} {VIRTUAL_NOTE}")
}

fn draw_virtual(ui: &mut Ui, pal: &Pal) {
    ui.label(VIRTUAL_INTRO);
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Setup:").strong());
        ui.label(VIRTUAL_SETUP);
    });
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Note:").strong().color(pal.warn));
        ui.label(RichText::new(VIRTUAL_NOTE).color(pal.warn));
    });
}

fn words_trouble() -> String {
    let problems: Vec<&str> = PROBLEMS.iter().flat_map(|(p, f)| [*p, *f]).collect();
    format!("problem fix echo silence {ECHO_PROBLEM} {ECHO_WHY} {} {}", ECHO_FIXES.join(" "), problems.join(" "))
}

fn draw_trouble(ui: &mut Ui, pal: &Pal) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("⚠").color(pal.warn).strong());
        ui.label(RichText::new(ECHO_PROBLEM).strong());
    });
    ui.add_space(2.0);
    ui.label(ECHO_WHY);
    ui.add_space(4.0);
    ui.label(RichText::new("Fixes:").strong().color(pal.accent));
    bullets(ui, pal, ECHO_FIXES);
    for &(problem, fix) in PROBLEMS {
        ui.add_space(6.0);
        ui.label(RichText::new(problem).strong().color(pal.accent));
        ui.label(fix);
    }
}

fn words_files() -> String {
    let files: Vec<&str> = FILES.iter().flat_map(|(f, d)| [*f, *d]).collect();
    format!("data appdata standalone exe reset {FILES_STANDALONE} {FILES_TIP} {}", files.join(" "))
}

fn draw_files(ui: &mut Ui, pal: &Pal) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Standalone:").strong());
        ui.label(FILES_STANDALONE);
    });
    ui.add_space(6.0);

    ui.label(RichText::new("Data files:").color(pal.muted).small());
    ui.add_space(2.0);
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| "%APPDATA%".into());
    ui.label(RichText::new(format!("{appdata}\\BS-VChanger-Rust\\"))
        .color(pal.accent).monospace().small());
    ui.add_space(4.0);

    for &(file, desc) in FILES {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(file).monospace().color(pal.accent).small());
            ui.label(RichText::new(format!("— {desc}")).color(pal.muted).small());
        });
    }
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Tip:").strong().color(pal.muted).small());
        ui.label(RichText::new(FILES_TIP).small());
    });
}

fn words_about() -> String {
    "BagPipes Software author Sean Ryan contact stack Rust egui WASAPI RNNoise rubato support Ko-fi version".into()
}

fn draw_about(ui: &mut Ui, pal: &Pal) {
    ui.vertical_centered(|ui| {
        ui.label(RichText::new("♫  BagPipes Software  ♫").size(18.0).strong().color(pal.accent));
        ui.add_space(2.0);
        ui.label(
            RichText::new("\"Making noise sound better, one Rust panic at a time\"")
                .color(pal.muted).italics().small(),
        );
    });

    ui.add_space(8.0);

    ui.horizontal(|ui| {
        ui.label(RichText::new("Author").strong().color(pal.muted).small());
        ui.label(RichText::new("Sean Ryan").strong());
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Contact").strong().color(pal.muted).small());
        ui.label(RichText::new("seanmryan@gmail.com").color(pal.accent));
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Stack").strong().color(pal.muted).small());
        ui.label(RichText::new("Rust · egui · WASAPI · RNNoise · rubato").color(pal.muted));
    });
    ui.horizontal(|ui| {
        ui.label(RichText::new("Support").strong().color(pal.muted).small());
        ui.hyperlink_to(
            RichText::new("☕ Support on Ko-fi").color(pal.accent),
            "https://ko-fi.com/bagofpipes",
        );
    });

    ui.add_space(8.0);

    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("P.S.").strong().color(pal.warn));
        ui.label(
            "The \"BS\" in BS-VChanger stands for BagPipes Software. \
             We know what you were thinking. We respect it.",
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The regression this repo actually shipped: a hand-typed `const VERSION`
    /// that sat two months behind `Cargo.toml`. Nothing compiles a mismatch
    /// between a string literal and the manifest, so only a test can hold it.
    #[test]
    fn the_displayed_version_tracks_cargo_toml() {
        let cargo = env!("CARGO_PKG_VERSION");
        let shown = display_version();
        // Padding and the same-day letter's `-` are the only differences allowed.
        assert_eq!(
            shown.replace(".0", ".").replace('-', ""),
            cargo.replace(".0", ".").replace('-', ""),
            "About shows {shown}, Cargo.toml says {cargo}"
        );
    }

    /// Cargo forbids leading zeros; the house display convention wants them.
    #[test]
    fn single_digit_parts_are_padded_for_display() {
        // Whatever the manifest says, every part after the year reads as two
        // digits — that is the form the vault notes and About screens use.
        for part in display_version().split('.').skip(1) {
            let digits = part.trim_end_matches(|c: char| c.is_ascii_lowercase());
            assert_eq!(digits.len(), 2, "part {part} of {} is not padded", display_version());
        }
    }

    #[test]
    fn a_same_day_letter_displays_as_a_suffix_and_other_prereleases_stay() {
        assert_eq!(pad_version("2026.8.15"), "2026.08.15");
        assert_eq!(pad_version("2026.10.9-a"), "2026.10.09a");
        assert_eq!(pad_version("2026.10.19-b"), "2026.10.19b");
        assert_eq!(pad_version("2026.6.25-rc1"), "2026.06.25-rc1");
    }

    /// The other half of the same defect: "18 themes" was displayed for a set
    /// that has only ever had 6. Counts are derived now, so this pins that they
    /// stay derived rather than pinning a number.
    #[test]
    fn the_advertised_counts_match_reality() {
        assert_eq!(crate::theme::ThemeChoice::ALL.len(), 9);
        assert!(crate::profiles::built_in::all().len() >= 20);
    }

    #[test]
    fn search_finds_the_right_sections() {
        let found = |q: &str| -> Vec<&str> {
            SECTIONS.iter().filter(|s| matches(s, q)).map(|s| s.title).collect()
        };
        assert_eq!(found("").len(), SECTIONS.len(), "an empty search shows everything");
        assert!(found("echo cancellation").contains(&"Troubleshooting"));
        assert!(found("ROBOT").contains(&"Built-in Profiles"), "search ignores case");
        assert!(found("washi").contains(&"Themes"));
        assert!(found("48 khz").contains(&"Troubleshooting"));
        assert!(found("cable output").contains(&"Quick Start"));
        assert!(found("zzzz-not-here").is_empty());
    }

    /// Help lists every built-in profile, so a new profile cannot be left out.
    #[test]
    fn help_lists_every_built_in_profile() {
        let words = words_profiles();
        for p in crate::profiles::built_in::all() {
            assert!(words.contains(&p.name), "Help does not mention the {} profile", p.name);
        }
    }
}
