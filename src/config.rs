//! Persistent settings: chosen language and selected options.
//!
//! Stored as TOML at `%APPDATA%\bbrust\config.toml`. Custom (user-supplied)
//! cleaners live next to it in `%APPDATA%\bbrust\cleaners\`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::i18n::Lang;

/// One remembered selection (`cleaner_id`, `option_id`).
#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Sel {
    pub cleaner: String,
    pub option: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct Config {
    /// `"en"` or `"ru"`.
    #[serde(default)]
    pub language: String,
    /// Files and folders that are never cleaned.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Delete [`Risk::Personal`](crate::risk::Risk) options for good instead of moving
    /// them to the recycle bin.
    #[serde(default)]
    pub personal_for_good: bool,
    /// 0 (before variables in rules worked) or [`VERSION`].
    #[serde(default)]
    pub version: u32,
    /// Remembered checkbox selections (last: TOML wants tables after plain values).
    #[serde(default)]
    pub selected: Vec<Sel>,
}

/// Since version 1 the rules for browser passwords, sessions etc. really delete, so
/// ticks made on them earlier are not trusted.
pub const VERSION: u32 = 1;

/// `%APPDATA%\bbrust` (falls back to the current directory if APPDATA is unset).
pub fn config_dir() -> PathBuf {
    std::env::var("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."))
        .join("bbrust")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Directory scanned for user-supplied CleanerML files (in addition to the
/// bundled `cleaners/`).
pub fn custom_cleaners_dir() -> PathBuf {
    config_dir().join("cleaners")
}

impl Config {
    pub fn load() -> Self {
        let path = config_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Config::default();
        };
        toml::from_str(&text).unwrap_or_else(|e| {
            // The next save would wipe the list of exclusions for good: keep a copy.
            log::warn!("{}: {e}", path.display());
            let _ = std::fs::copy(&path, path.with_extension("toml.bad"));
            Config::default()
        })
    }

    /// Written aside and then renamed, so a crash cannot leave half a file.
    pub fn save(&self) {
        let path = config_path();
        let new = path.with_extension("toml.new");
        let saved = std::fs::create_dir_all(config_dir()).is_ok()
            && toml::to_string_pretty(self).is_ok_and(|text| std::fs::write(&new, text).is_ok())
            && std::fs::rename(&new, &path).is_ok();
        if !saved {
            log::warn!("could not save {}", path.display());
        }
    }
}

pub fn lang_to_str(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en",
        Lang::Ru => "ru",
    }
}

pub fn lang_from_str(s: &str) -> Lang {
    if s == "ru" {
        Lang::Ru
    } else {
        Lang::En
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_through_toml() {
        let cfg = Config {
            language: "ru".into(),
            exclude: vec!["C:\\keep".into()],
            version: VERSION,
            personal_for_good: true,
            selected: vec![
                Sel {
                    cleaner: "firefox".into(),
                    option: "cache".into(),
                },
                Sel {
                    cleaner: "adobe_reader".into(),
                    option: "tmp".into(),
                },
            ],
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.language, "ru");
        assert_eq!(back.selected.len(), 2);
        assert_eq!((back.exclude[0].as_str(), back.version), ("C:\\keep", VERSION));
        assert_eq!(toml::from_str::<Config>("language = 'ru'").unwrap().version, 0);
        assert_eq!(back.selected[0].cleaner, "firefox");
        assert_eq!(lang_from_str(&back.language), Lang::Ru);
    }
}
