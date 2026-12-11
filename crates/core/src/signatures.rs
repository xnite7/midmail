//! One signature per account, kept in signatures.json next to the config.

use std::collections::HashMap;

fn path() -> std::path::PathBuf {
    crate::paths::data_dir().join("signatures.json")
}

pub fn load() -> HashMap<String, String> {
    std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save(map: &HashMap<String, String>) {
    if let Ok(s) = serde_json::to_string_pretty(map) {
        let _ = std::fs::write(path(), s);
    }
}

/// "\n\n-- \nName" style block to append to a new message body ("" when none).
pub fn block(sig: &str) -> String {
    let t = sig.trim_end();
    if t.is_empty() { String::new() } else { format!("\n\n{t}") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn block_shape() {
        assert_eq!(super::block("  "), "");
        assert_eq!(super::block("Sultan\n"), "\n\nSultan");
    }
}
