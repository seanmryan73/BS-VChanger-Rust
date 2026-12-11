use serde::{Deserialize, Serialize};
use crate::theme::ThemeChoice;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppSettings {
    pub input_device_name:   Option<String>,
    pub monitor_device_name: Option<String>,
    pub virtual_device_name: Option<String>,
    pub monitor_enabled:     bool,
    pub virtual_enabled:     bool,
    pub last_profile_name:   Option<String>,
    pub theme:               ThemeChoice,
    #[serde(default = "default_category_expanded")]
    pub category_expanded:   [bool; 4],
    #[serde(default)]
    pub auto_start:          bool,
    #[serde(default = "default_input_gain")]
    pub input_gain:          f32,
    /// Volume of the processed voice on both outputs. 0.0 is a real setting
    /// (muted) and is kept; an older settings file without it loads as 1.0.
    #[serde(default = "default_output_volume")]
    pub output_volume:       f32,
}

fn default_category_expanded() -> [bool; 4] {
    [true; 4]
}

fn default_input_gain() -> f32 { 1.0 }

fn default_output_volume() -> f32 { 1.0 }

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            input_device_name:   None,
            monitor_device_name: None,
            virtual_device_name: None,
            monitor_enabled:     true,
            virtual_enabled:     false,
            last_profile_name:   Some("BagPipe Clean".into()),
            theme:               ThemeChoice::ColdSteel,
            category_expanded:   [true; 4],
            auto_start:          false,
            input_gain:          1.0,
            output_volume:       1.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_settings_file_loads_full_output_volume() {
        let mut json = serde_json::to_value(AppSettings::default()).unwrap();
        json.as_object_mut().unwrap().remove("output_volume");
        let loaded: AppSettings = serde_json::from_value(json).unwrap();
        assert_eq!(loaded.output_volume, 1.0);
    }

    #[test]
    fn muted_output_volume_is_kept() {
        let s = AppSettings { output_volume: 0.0, ..AppSettings::default() };
        let back: AppSettings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.output_volume, 0.0);
    }
}
