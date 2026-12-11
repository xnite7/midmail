use std::path::PathBuf;

/// `%APPDATA%\midmail` on Windows. Override with `MIDMAIL_DATA` (used by tests / portable installs).
pub fn data_dir() -> PathBuf {
    let dir = std::env::var_os("MIDMAIL_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("midmail"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn db_path() -> PathBuf {
    data_dir().join("mail.db")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}
