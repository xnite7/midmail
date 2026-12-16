//! UI preferences that change while the app runs (kept apart from config.toml so we never rewrite your OAuth settings).

use serde::{Deserialize, Serialize};

/// How a new code / mail shows up in floating mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AlertStyle {
    /// black shape that melts out of the top-right screen edge
    #[default]
    Notch,
    /// light card that slides in from the right
    Toast,
}

/// Light / dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemePref {
    /// follow Windows
    #[default]
    System,
    Light,
    Dark,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    /// false = floating: always top-right, above everything, toasts on new mail.
    /// true  = desktop widget: sits on the desktop like a normal widget.
    #[serde(default)]
    pub desktop_mode: bool,
    /// desktop mode: never fold into the pill
    #[serde(default)]
    pub keep_expanded: bool,
    /// desktop mode: stay above other windows
    #[serde(default)]
    pub desktop_on_top: bool,
    #[serde(default)]
    pub alert_style: AlertStyle,
    #[serde(default)]
    pub theme: ThemePref,
    /// floating notch tucks into the corner until the mouse touches it
    #[serde(default)]
    pub notch_autohide: bool,
    /// see-through window with the desktop blurred behind it
    #[serde(default = "yes")]
    pub glass: bool,
    /// glass: 0 = nearly solid .. 1 = mostly see-through
    #[serde(default = "half")]
    pub glass_clear: f32,
    /// glass tint as a hue 0..1; None = the midnite purple-blue gradient
    #[serde(default)]
    pub glass_tint: Option<f32>,
}

fn half() -> f32 {
    0.5
}

impl Default for Prefs {
    fn default() -> Self {
        Self { desktop_mode: false, keep_expanded: false, desktop_on_top: false, alert_style: AlertStyle::Notch, theme: ThemePref::System, notch_autohide: false, glass: true, glass_clear: 0.5, glass_tint: None }
    }
}

impl Prefs {
    fn path() -> std::path::PathBuf {
        crate::paths::data_dir().join("prefs.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn save(&self) {
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = std::fs::create_dir_all(Self::path().parent().unwrap());
            let _ = std::fs::write(Self::path(), s);
        }
    }

    /// Should the widget window sit above everything?
    pub fn on_top(&self) -> bool {
        !self.desktop_mode || self.desktop_on_top
    }

    /// Does the widget fold into a pill when idle?
    pub fn folds(&self) -> bool {
        !(self.desktop_mode && self.keep_expanded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes() {
        let mut p = Prefs::default();
        assert!(p.on_top() && p.folds()); // floating: on top, folds
        p.desktop_mode = true;
        assert!(!p.on_top()); // desktop: behind windows unless asked
        p.desktop_on_top = true;
        assert!(p.on_top());
        p.keep_expanded = true;
        assert!(!p.folds());
    }
}
