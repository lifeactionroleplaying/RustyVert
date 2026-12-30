use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    De,
    En,
}

impl Language {
    pub fn tr<'a>(self, de: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::De => de,
            Self::En => en,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    Dark,
    Light,
    System,
}

/// Fensterstil, unabhängig von Hell/Dunkel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Effect {
    Solid,
    Translucent,
    Mica,
    /// Frühere Versionen kannten "Glass"; ohne Alias gingen alle Einstellungen verloren.
    #[serde(alias = "Glass")]
    Acrylic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub language: Language,
    pub theme: Theme,
    pub effect: Effect,
    /// Deckkraft der Flächen (0.2–1.0), außer bei `Solid`.
    pub opacity: f32,
    pub output_dir: Option<PathBuf>,
    pub jobs: usize,
    /// Videos auf der Grafikkarte berechnen.
    pub hardware: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let jobs = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).max(1));
        Self { language: Language::De, theme: Theme::Dark, effect: Effect::Solid, opacity: 0.7, output_dir: None, jobs, hardware: false }
    }
}

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("RustyVert").join("settings.toml"))
}

impl Settings {
    /// Fehlende oder kaputte Datei ergibt die Standardwerte.
    pub fn load() -> Self {
        file()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = file() else { return };
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            std::fs::write(&path, toml::to_string(self).map_err(std::io::Error::other)?)
        };
        if let Err(e) = write() {
            tracing::warn!(%e, "Einstellungen nicht gespeichert");
        }
    }
}
