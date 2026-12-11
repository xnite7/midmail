//! Self-update from GitHub Releases. CI publishes `build-<n>` with midmail-windows-x64.zip;
//! the app downloads it, swaps its own files (Windows lets you rename a running .exe) and restarts.

use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use serde_json::Value;

pub const REPO: &str = "xnite7/midmail";
const ASSET: &str = "midmail-windows-x64.zip";

/// Build number baked in by CI (`MIDMAIL_BUILD`); local builds are 0, so any release beats them.
pub fn current_build() -> u64 {
    option_env!("MIDMAIL_BUILD").and_then(|s| s.trim().parse().ok()).unwrap_or(0)
}

pub fn parse_build(tag: &str) -> Option<u64> {
    tag.trim().strip_prefix("build-")?.parse().ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub build: u64,
    pub url: String,
}

pub fn pick(v: &Value) -> Option<Release> {
    let build = parse_build(v["tag_name"].as_str()?)?;
    let url = v["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?["browser_download_url"].as_str()?.to_string();
    Some(Release { build, url })
}

pub async fn latest(http: &reqwest::Client) -> Result<Option<Release>> {
    let r = http
        .get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("User-Agent", "midmail")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;
    if r.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None); // no releases yet
    }
    let v: Value = r.error_for_status()?.json().await?;
    Ok(pick(&v).filter(|r| r.build > current_build()))
}

pub async fn download(http: &reqwest::Client, rel: &Release) -> Result<PathBuf> {
    let bytes = http.get(&rel.url).header("User-Agent", "midmail").send().await?.error_for_status()?.bytes().await?;
    let dir = crate::paths::data_dir().join("update");
    std::fs::create_dir_all(&dir)?;
    let p = dir.join(format!("build-{}.zip", rel.build));
    std::fs::write(&p, &bytes)?;
    Ok(p)
}

/// Move a file that may be running out of the way, then write the new one in its place.
fn replace(target: &Path, data: &[u8]) -> Result<()> {
    if target.exists() {
        let mut old = target.with_extension("old");
        if old.exists() && std::fs::remove_file(&old).is_err() {
            old = target.with_extension(format!("old{}", crate::now()));
        }
        std::fs::rename(target, &old).with_context(|| format!("moving {}", target.display()))?;
    }
    std::fs::write(target, data).with_context(|| format!("writing {}", target.display()))
}

/// Unpack the release next to the running exe: the two programs and the Chrome extension.
pub fn install(zip_path: &Path, dir: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let mut wrote_app = false;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        if f.is_dir() {
            continue;
        }
        let name = f.name().replace('\\', "/");
        let keep = name == "midmail.exe" || name == "midmail-host.exe" || name.starts_with("extension/");
        if !keep || name.contains("..") {
            continue;
        }
        let mut data = vec![];
        f.read_to_end(&mut data)?;
        let target = dir.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if name.ends_with(".exe") {
            replace(&target, &data)?;
            wrote_app |= name == "midmail.exe";
        } else {
            std::fs::write(&target, &data)?;
        }
    }
    if !wrote_app {
        return Err(anyhow!("release zip had no midmail.exe"));
    }
    let _ = std::fs::remove_file(zip_path);
    Ok(())
}

/// Leftovers from the last swap (they're free once the old process is gone).
pub fn cleanup(dir: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.contains(".old") && (n.starts_with("midmail.") || n.starts_with("midmail-host.")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn picks_release() {
        let v = serde_json::json!({"tag_name": "build-42", "assets": [{"name": "x.txt", "browser_download_url": "a"}, {"name": ASSET, "browser_download_url": "https://dl/z.zip"}]});
        assert_eq!(pick(&v), Some(Release { build: 42, url: "https://dl/z.zip".into() }));
        assert_eq!(parse_build("v1.0"), None);
    }

    #[test]
    fn installs_and_swaps() {
        let dir = std::env::temp_dir().join(format!("mm-upd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("midmail.exe"), b"old").unwrap();
        let zp = dir.join("r.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (n, d) in [("midmail.exe", "new"), ("midmail-host.exe", "host"), ("extension/manifest.json", "{}"), ("README.md", "x"), ("../evil", "x")] {
                w.start_file(n, o).unwrap();
                w.write_all(d.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        install(&zp, &dir).unwrap();
        assert_eq!(std::fs::read(dir.join("midmail.exe")).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.join("midmail.old")).unwrap(), b"old");
        assert!(dir.join("extension/manifest.json").exists());
        assert!(!dir.join("README.md").exists());
        cleanup(&dir);
        assert!(!dir.join("midmail.old").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
