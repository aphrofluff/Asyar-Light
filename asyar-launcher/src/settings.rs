//! User preferences, persisted as JSON in the profile folder.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeChoice {
    pub const ALL: [ThemeChoice; 3] = [ThemeChoice::System, ThemeChoice::Light, ThemeChoice::Dark];

    pub fn index(self) -> i32 {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0) as i32
    }

    pub fn from_index(i: i32) -> Self {
        Self::ALL
            .get(i.max(0) as usize)
            .copied()
            .unwrap_or_default()
    }
}

/// Number notation choices shown in settings, in display order, as the
/// calculator crate's preference strings.
pub const NUMBER_FORMATS: [&str; 3] = ["auto", "point", "comma"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub hotkey: String,
    pub theme: ThemeChoice,
    pub currency: String,
    pub number_format: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: "Alt+Space".to_string(),
            theme: ThemeChoice::System,
            currency: "USD".to_string(),
            number_format: "auto".to_string(),
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        write_atomic(
            path,
            &serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?,
        )
    }

    pub fn number_format_index(&self) -> i32 {
        NUMBER_FORMATS
            .iter()
            .position(|f| *f == self.number_format)
            .unwrap_or(0) as i32
    }
}

/// Writes through a temp file so a crash never leaves half a file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// The profile folder: `%APPDATA%\org.asyar.light`, or
/// `%APPDATA%\org.asyar.light.<profile>` when `ASYAR_LIGHT_PROFILE` is set
/// (used by tests and benchmarks so they never touch the real profile).
pub fn data_dir(profile: &str) -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    if profile.is_empty() {
        base.join("org.asyar.light")
    } else {
        base.join(format!("org.asyar.light.{profile}"))
    }
}

/// What the default-currency field holds while it is being typed into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CurrencyEntry {
    /// Fewer than three letters so far: nothing to save, and nothing wrong.
    Incomplete,
    /// A code there are exchange rates for.
    Known(String),
    /// Three letters that are not a currency.
    Unknown(String),
}

/// What the field shows for what was typed: letters only, in capitals, three
/// at most. A currency code cannot be anything else, so nothing else is kept.
pub fn currency_text(typed: &str) -> String {
    typed
        .chars()
        .filter(char::is_ascii_alphabetic)
        .take(3)
        .collect::<String>()
        .to_ascii_uppercase()
}

/// What the field keeps while it is searched: letters, spaces and the
/// punctuation currency names are written with, as typed, so a currency can
/// be found by its name, pasted as displayed, as well as by its code.
pub fn currency_query(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| c.is_alphabetic() || " -'.()".contains(*c))
        .take(40)
        .collect()
}

/// Judges a typed code. `has_rate` says whether a code can be converted.
pub fn currency_entry(typed: &str, has_rate: impl Fn(&str) -> bool) -> CurrencyEntry {
    let code = currency_text(typed);
    if code.len() < 3 {
        CurrencyEntry::Incomplete
    } else if has_rate(&code) {
        CurrencyEntry::Known(code)
    } else {
        CurrencyEntry::Unknown(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(s.theme, ThemeChoice::Dark);
        assert_eq!(s.hotkey, "Alt+Space");
        assert_eq!(s.currency, "USD");
    }

    #[test]
    fn corrupt_file_loads_defaults() {
        let dir = std::env::temp_dir().join(format!("asyar-light-test-{}", std::process::id()));
        let path = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        let custom = Settings {
            currency: "EUR".into(),
            ..Settings::default()
        };
        custom.save(&path).unwrap();
        assert_eq!(Settings::load(&path), custom);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn theme_and_format_indices_round_trip() {
        for t in ThemeChoice::ALL {
            assert_eq!(ThemeChoice::from_index(t.index()), t);
        }
        assert_eq!(ThemeChoice::from_index(99), ThemeChoice::System);
        let s = Settings {
            number_format: "comma".into(),
            ..Settings::default()
        };
        assert_eq!(s.number_format_index(), 2);
    }

    #[test]
    fn typed_currency_is_shown_as_a_code() {
        assert_eq!(currency_text("e"), "E");
        assert_eq!(currency_text(" eur "), "EUR");
        assert_eq!(currency_text("euro"), "EUR");
        assert_eq!(currency_text("e1r5"), "ER");
        assert_eq!(currency_text(""), "");
    }

    #[test]
    fn a_currency_is_only_wrong_once_it_is_complete() {
        let has_rate = |code: &str| code == "EUR" || code == "USD";
        assert_eq!(currency_entry("", has_rate), CurrencyEntry::Incomplete);
        assert_eq!(currency_entry("e", has_rate), CurrencyEntry::Incomplete);
        assert_eq!(currency_entry("eu", has_rate), CurrencyEntry::Incomplete);
        assert_eq!(
            currency_entry("eur", has_rate),
            CurrencyEntry::Known("EUR".into())
        );
        assert_eq!(
            currency_entry("xyz", has_rate),
            CurrencyEntry::Unknown("XYZ".into())
        );
    }

    #[test]
    fn profiles_use_separate_folders() {
        assert_ne!(data_dir(""), data_dir("audit"));
        assert!(data_dir("audit").ends_with("org.asyar.light.audit"));
    }
}
