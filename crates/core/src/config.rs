use serde::{Deserialize, Serialize};

use crate::paths;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GoogleCfg {
    pub client_id: String,
    pub client_secret: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MicrosoftCfg {
    pub client_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub google: GoogleCfg,
    #[serde(default)]
    pub microsoft: MicrosoftCfg,
    /// poll interval (seconds) while a window is focused
    #[serde(default = "d_active")]
    pub poll_active_secs: u64,
    /// poll interval (seconds) when nothing is focused
    #[serde(default = "d_idle")]
    pub poll_idle_secs: u64,
    /// keep the desktop widget above other windows
    #[serde(default)]
    pub widget_on_top: bool,
    /// show the desktop widget at startup
    #[serde(default = "d_true")]
    pub widget_enabled: bool,
    /// OS notifications for new mail / codes
    #[serde(default = "d_true")]
    pub notifications: bool,
    /// for the ✨ helpers (summaries, draft replies)
    #[serde(default)]
    pub anthropic_api_key: String,
    #[serde(default)]
    pub ai_model: String,
}

fn d_true() -> bool {
    true
}

fn d_active() -> u64 {
    5
}
fn d_idle() -> u64 {
    20
}

impl Default for Config {
    fn default() -> Self {
        Self { google: Default::default(), microsoft: Default::default(), poll_active_secs: 5, poll_idle_secs: 20, widget_on_top: false, widget_enabled: true, notifications: true, anthropic_api_key: String::new(), ai_model: String::new() }
    }
}

#[allow(dead_code)]
const TEMPLATE: &str = r#"# midmail config
# Google: console.cloud.google.com -> APIs & Services -> Credentials -> OAuth client ID -> "Desktop app".
#         Enable the Gmail API, and set the consent screen to "In production" (otherwise tokens die after 7 days).
[google]
client_id = ""
client_secret = ""

# Microsoft: entra.microsoft.com -> App registrations -> New -> "Personal + work accounts",
#            Redirect URI (Mobile and desktop) = http://localhost, API permissions: Mail.ReadWrite, Mail.Send, User.Read, offline_access
[microsoft]
client_id = ""

poll_active_secs = 5
poll_idle_secs = 20

widget_enabled = true
widget_on_top = false
notifications = true

# ✨ AI helpers (summary, draft reply): console.anthropic.com -> API keys
anthropic_api_key = ""
ai_model = "claude-haiku-5-5"
"#;

/// Settings live in memory and are edited from the Settings screen.
pub type SharedConfig = std::sync::Arc<std::sync::RwLock<Config>>;

impl Config {
    /// Write to disk (the file is just storage now; nobody edits it by hand).
    pub fn save(&self) {
        if let Ok(s) = toml::to_string_pretty(self) {
            let _ = std::fs::write(paths::config_path(), s);
        }
    }

    pub fn load() -> Self {
        let p = paths::config_path();
        match std::fs::read_to_string(&p) {
            Ok(s) => toml::from_str(&s).unwrap_or_default(),
            Err(_) => Config::default(),
        }
    }

    pub fn google_ready(&self) -> bool {
        !self.google.client_id.trim().is_empty()
    }
    pub fn microsoft_ready(&self) -> bool {
        !self.microsoft.client_id.trim().is_empty()
    }
}
