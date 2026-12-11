//! OAuth2 (PKCE, loopback redirect) for Google and Microsoft, plus token storage/refresh.
//! Tokens live in Windows Credential Manager (file fallback with 0600 on other OSes, for dev).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

use crate::config::Config;
use crate::model::{now, Provider};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tokens {
    pub access: String,
    pub refresh: String,
    pub expires_at: i64,
}

// ---------------- secret storage ----------------
//
// Tokens are encrypted (ChaCha20-Poly1305) into `tokens/<account>.bin`. The 32-byte key lives in
// Windows Credential Manager (a key file with 0600 perms elsewhere, for dev). The key — not the
// tokens — goes in the credential store because Microsoft tokens are bigger than a credential blob allows.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}
fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(windows)]
fn master_key() -> Result<[u8; 32]> {
    let entry = keyring::Entry::new("midmail", "master-key")?;
    match entry.get_password() {
        Ok(h) => from_hex(&h).and_then(|v| v.try_into().ok()).ok_or_else(|| anyhow!("corrupt master key in credential store")),
        Err(keyring::Error::NoEntry) => {
            let mut k = [0u8; 32];
            rand::thread_rng().fill_bytes(&mut k);
            entry.set_password(&to_hex(&k))?;
            Ok(k)
        }
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(windows))]
fn master_key() -> Result<[u8; 32]> {
    use std::os::unix::fs::PermissionsExt;
    let p = crate::paths::data_dir().join("master.key");
    if let Ok(h) = std::fs::read_to_string(&p) {
        if let Some(k) = from_hex(h.trim()).and_then(|v| v.try_into().ok()) {
            return Ok(k);
        }
    }
    let mut k = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut k);
    std::fs::write(&p, to_hex(&k))?;
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
    Ok(k)
}

fn secret_file(account_id: &str) -> std::path::PathBuf {
    let dir = crate::paths::data_dir().join("tokens");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("{}.bin", account_id.replace([':', '/', '\\', '@'], "_")))
}

fn encrypt_tokens(t: &Tokens, key: &[u8; 32]) -> Result<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let mut nonce = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(Nonce::from_slice(&nonce), serde_json::to_vec(t)?.as_ref())
        .map_err(|_| anyhow!("encryption failed"))?;
    let mut out = nonce.to_vec();
    out.extend(ct);
    Ok(out)
}

fn decrypt_tokens(data: &[u8], key: &[u8; 32]) -> Result<Tokens> {
    if data.len() < 13 {
        bail!("token file too short");
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    let pt = cipher
        .decrypt(Nonce::from_slice(&data[..12]), &data[12..])
        .map_err(|_| anyhow!("could not decrypt tokens (wrong key?)"))?;
    Ok(serde_json::from_slice(&pt)?)
}

fn store_secret(account_id: &str, t: &Tokens) -> Result<()> {
    let key = master_key()?;
    let p = secret_file(account_id);
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, encrypt_tokens(t, &key)?)?;
    std::fs::rename(&tmp, &p)?; // atomic replace
    Ok(())
}

fn load_secret(account_id: &str) -> Result<Option<Tokens>> {
    match std::fs::read(secret_file(account_id)) {
        Ok(d) => Ok(Some(decrypt_tokens(&d, &master_key()?)?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub fn delete_secret(account_id: &str) {
    let _ = std::fs::remove_file(secret_file(account_id));
}

// ---------------- endpoints ----------------

struct Endpoints {
    auth: &'static str,
    token: &'static str,
    scope: &'static str,
    redirect_host: &'static str,
}

fn endpoints(p: Provider) -> Endpoints {
    match p {
        Provider::Gmail => Endpoints {
            auth: "https://accounts.google.com/o/oauth2/v2/auth",
            token: "https://oauth2.googleapis.com/token",
            scope: "openid email https://www.googleapis.com/auth/gmail.modify",
            redirect_host: "127.0.0.1",
        },
        Provider::Outlook => Endpoints {
            auth: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
            token: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            scope: "offline_access User.Read Mail.ReadWrite Mail.Send",
            redirect_host: "localhost",
        },
    }
}

fn client_creds(cfg: &Config, p: Provider) -> Result<(String, Option<String>)> {
    match p {
        Provider::Gmail => {
            if !cfg.google_ready() {
                bail!("Google client_id missing in config.toml");
            }
            let s = cfg.google.client_secret.trim();
            Ok((cfg.google.client_id.trim().to_string(), (!s.is_empty()).then(|| s.to_string())))
        }
        Provider::Outlook => {
            if !cfg.microsoft_ready() {
                bail!("Microsoft client_id missing in config.toml");
            }
            Ok((cfg.microsoft.client_id.trim().to_string(), None))
        }
    }
}

fn rand_url_string(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: i64,
}

// ---------------- manager ----------------

#[derive(Clone)]
pub struct Auth {
    cfg: crate::config::SharedConfig,
    http: reqwest::Client,
    cache: Arc<Mutex<HashMap<String, Tokens>>>,
}

impl Auth {
    pub fn new(cfg: crate::config::SharedConfig, http: reqwest::Client) -> Self {
        Self { cfg, http, cache: Default::default() }
    }

    /// Full interactive login. Returns (email, tokens) — caller stores via `save`.
    pub async fn login(&self, p: Provider) -> Result<(String, Tokens)> {
        let ep = endpoints(p);
        let (client_id, client_secret) = client_creds(&self.cfg.read().unwrap(), p)?;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let redirect = format!("http://{}:{}", ep.redirect_host, port);

        let verifier = rand_url_string(48);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = rand_url_string(16);

        let mut url = url::Url::parse(ep.auth)?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("client_id", &client_id)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &redirect)
                .append_pair("scope", ep.scope)
                .append_pair("state", &state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            if p == Provider::Gmail {
                q.append_pair("access_type", "offline").append_pair("prompt", "consent");
            } else {
                q.append_pair("prompt", "select_account");
            }
        }
        webbrowser::open(url.as_str()).context("could not open the browser")?;

        let code = tokio::time::timeout(Duration::from_secs(300), wait_for_code(listener, &state))
            .await
            .map_err(|_| anyhow!("sign-in timed out"))??;

        let mut form = vec![
            ("client_id", client_id.clone()),
            ("code", code),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code".to_string()),
            ("redirect_uri", redirect),
        ];
        if let Some(s) = &client_secret {
            form.push(("client_secret", s.clone()));
        }
        let resp: TokenResp = self.post_token(ep.token, &form).await?;
        let tokens = Tokens {
            access: resp.access_token,
            refresh: resp.refresh_token.ok_or_else(|| anyhow!("no refresh token returned"))?,
            expires_at: now() + resp.expires_in,
        };
        let email = self.fetch_email(p, &tokens.access).await?;
        Ok((email, tokens))
    }

    async fn post_token(&self, url: &str, form: &[(&str, String)]) -> Result<TokenResp> {
        let r = self.http.post(url).form(form).send().await?;
        if !r.status().is_success() {
            let status = r.status();
            let body = r.text().await.unwrap_or_default();
            bail!("token endpoint {status}: {body}");
        }
        Ok(r.json().await?)
    }

    async fn fetch_email(&self, p: Provider, access: &str) -> Result<String> {
        match p {
            Provider::Gmail => {
                let v: serde_json::Value =
                    self.http.get("https://openidconnect.googleapis.com/v1/userinfo").bearer_auth(access).send().await?.json().await?;
                v["email"].as_str().map(str::to_string).ok_or_else(|| anyhow!("no email in userinfo"))
            }
            Provider::Outlook => {
                let v: serde_json::Value =
                    self.http.get("https://graph.microsoft.com/v1.0/me").bearer_auth(access).send().await?.json().await?;
                v["mail"]
                    .as_str()
                    .or_else(|| v["userPrincipalName"].as_str())
                    .map(str::to_string)
                    .ok_or_else(|| anyhow!("no email in /me"))
            }
        }
    }

    pub async fn save(&self, account_id: &str, t: Tokens) -> Result<()> {
        store_secret(account_id, &t)?;
        self.cache.lock().await.insert(account_id.to_string(), t);
        Ok(())
    }

    pub async fn forget(&self, account_id: &str) {
        delete_secret(account_id);
        self.cache.lock().await.remove(account_id);
    }

    /// A valid access token, refreshing when < 60s remain.
    pub async fn access_token(&self, p: Provider, account_id: &str) -> Result<String> {
        let mut cache = self.cache.lock().await;
        let cur = match cache.get(account_id) {
            Some(t) => t.clone(),
            None => {
                let t = load_secret(account_id)?.ok_or_else(|| anyhow!("signed out"))?;
                cache.insert(account_id.to_string(), t.clone());
                t
            }
        };
        if cur.expires_at - now() > 60 {
            return Ok(cur.access);
        }
        let ep = endpoints(p);
        let (client_id, client_secret) = client_creds(&self.cfg.read().unwrap(), p)?;
        let mut form = vec![
            ("client_id", client_id),
            ("grant_type", "refresh_token".to_string()),
            ("refresh_token", cur.refresh.clone()),
        ];
        if p == Provider::Outlook {
            form.push(("scope", ep.scope.to_string()));
        }
        if let Some(s) = client_secret {
            form.push(("client_secret", s));
        }
        let resp = self.post_token(ep.token, &form).await?;
        let t = Tokens {
            access: resp.access_token,
            refresh: resp.refresh_token.unwrap_or(cur.refresh),
            expires_at: now() + resp.expires_in,
        };
        store_secret(account_id, &t)?;
        let a = t.access.clone();
        cache.insert(account_id.to_string(), t);
        Ok(a)
    }
}

async fn wait_for_code(listener: TcpListener, expect_state: &str) -> Result<String> {
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await?;
        let req = String::from_utf8_lossy(&buf[..n]).to_string();
        let line = req.lines().next().unwrap_or("");
        let path = line.split_whitespace().nth(1).unwrap_or("/");
        let parsed = url::Url::parse(&format!("http://x{path}"))?;
        let q: HashMap<_, _> = parsed.query_pairs().into_owned().collect();

        let (status, msg, result) = if let Some(err) = q.get("error") {
            ("400 Bad Request", format!("Sign-in failed: {err}"), Some(Err(anyhow!("sign-in error: {err}"))))
        } else if let (Some(code), Some(st)) = (q.get("code"), q.get("state")) {
            if st == expect_state {
                ("200 OK", "Signed in. You can close this tab and go back to midmail.".to_string(), Some(Ok(code.clone())))
            } else {
                ("400 Bad Request", "State mismatch.".to_string(), Some(Err(anyhow!("OAuth state mismatch"))))
            }
        } else {
            ("404 Not Found", "Not found".to_string(), None) // favicon etc.
        };
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>midmail</title><body style=\"font:16px system-ui;background:#0b0b10;color:#eee;display:grid;place-items:center;height:100vh\"><div>{msg}</div>"
        );
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
            html.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        if let Some(r) = result {
            return r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_roundtrip_and_tamper() {
        let key = [7u8; 32];
        let t = Tokens { access: "a".repeat(3000), refresh: "r".repeat(1500), expires_at: 123 };
        let enc = encrypt_tokens(&t, &key).unwrap();
        let back = decrypt_tokens(&enc, &key).unwrap();
        assert_eq!(back.access.len(), 3000);
        assert_eq!(back.expires_at, 123);
        let mut bad = enc.clone();
        let n = bad.len();
        bad[n - 1] ^= 1;
        assert!(decrypt_tokens(&bad, &key).is_err());
        assert!(decrypt_tokens(&enc, &[8u8; 32]).is_err());
    }

    #[test]
    fn hex_roundtrip() {
        let b = [0u8, 15, 16, 255];
        assert_eq!(from_hex(&to_hex(&b)).unwrap(), b);
        assert!(from_hex("abc").is_none());
    }
}
