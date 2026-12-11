//! Native messaging host. Chrome launches it per message (`sendNativeMessage`):
//! 4-byte little-endian length + JSON on stdin, same framing on stdout.
//! Read-only on the DB, answers only the midmail extension.

use std::io::{Read, Write};

use midmail_core::{engine::OTP_MAX_AGE_SECS, paths, Db};
use serde::{Deserialize, Serialize};

/// Must match the key pinned in extension/manifest.json.
const ALLOWED_ORIGIN: &str = "chrome-extension://aandclnogjbacecgafhghfbkpheohjob/";

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Req {
    Ping,
    GetOtps { host: Option<String> },
}

#[derive(Serialize)]
struct OtpOut {
    code: String,
    issuer: String,
    subject: String,
    received: i64,
    age_secs: i64,
    /// issuer looks related to the page's host (ranked first)
    matches_site: bool,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Resp {
    Pong { ok: bool, version: &'static str },
    Otps { otps: Vec<OtpOut> },
    Err { error: String },
}

fn read_msg() -> Option<Vec<u8>> {
    let mut len = [0u8; 4];
    std::io::stdin().read_exact(&mut len).ok()?;
    let n = u32::from_le_bytes(len) as usize;
    if n == 0 || n > 1_000_000 {
        return None;
    }
    let mut buf = vec![0u8; n];
    std::io::stdin().read_exact(&mut buf).ok()?;
    Some(buf)
}

fn write_msg(r: &Resp) {
    let bytes = serde_json::to_vec(r).unwrap_or_default();
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&(bytes.len() as u32).to_le_bytes());
    let _ = out.write_all(&bytes);
    let _ = out.flush();
}

fn site_matches(issuer: &str, host: &str) -> bool {
    let i: String = issuer.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let h: String = host.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    i.len() >= 3 && h.contains(&i)
}

fn handle(req: Req) -> Resp {
    match req {
        Req::Ping => Resp::Pong { ok: true, version: env!("CARGO_PKG_VERSION") },
        Req::GetOtps { host } => {
            let path = paths::db_path();
            if !path.exists() {
                return Resp::Otps { otps: vec![] };
            }
            let db = match Db::open_readonly(&path) {
                Ok(d) => d,
                Err(e) => return Resp::Err { error: e.to_string() },
            };
            let now = midmail_core::now();
            let rows = match db.fresh_otps(OTP_MAX_AGE_SECS, 5) {
                Ok(r) => r,
                Err(e) => return Resp::Err { error: e.to_string() },
            };
            let host = host.unwrap_or_default();
            let mut out: Vec<OtpOut> = rows
                .into_iter()
                .map(|o| OtpOut {
                    matches_site: !host.is_empty() && site_matches(&o.issuer, &host),
                    age_secs: now - o.received,
                    code: o.code,
                    issuer: o.issuer,
                    subject: o.subject,
                    received: o.received,
                })
                .collect();
            // site matches first, then newest
            out.sort_by(|a, b| b.matches_site.cmp(&a.matches_site).then(b.received.cmp(&a.received)));
            Resp::Otps { otps: out }
        }
    }
}

fn main() {
    // Chrome passes the calling extension's origin as the first argument.
    let origin = std::env::args().nth(1).unwrap_or_default();
    if origin != ALLOWED_ORIGIN {
        eprintln!("midmail-host: refusing origin {origin:?}");
        std::process::exit(2);
    }
    while let Some(buf) = read_msg() {
        let resp = match serde_json::from_slice::<Req>(&buf) {
            Ok(r) => handle(r),
            Err(e) => Resp::Err { error: format!("bad request: {e}") },
        };
        write_msg(&resp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_ranking() {
        assert!(site_matches("Google", "accounts.google.com"));
        assert!(site_matches("GitHub", "github.com"));
        assert!(!site_matches("Google", "github.com"));
        assert!(!site_matches("X", "x.com")); // too short to trust
    }
}
