//! The background engine: one tokio runtime, one polling task per account, commands from the UI.
//! UI talks to it through `Engine` (non-async methods) and listens on the `Event` channel.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Result};
use async_channel::{Receiver, Sender};
use tokio::runtime::Runtime;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::auth::Auth;
use crate::config::Config;
use crate::db::Db;
use crate::model::{now, Account, Draft, Message, OtpRow, Provider};
use crate::{gmail, graph, otp};

/// A code is only offered for this long after the mail arrived.
pub const OTP_MAX_AGE_SECS: i64 = 15 * 60;
const KEEP_PER_ACCOUNT: usize = 400;

#[derive(Debug, Clone)]
pub enum Event {
    /// DB changed for this account (UI should reload lists).
    Synced { account_id: String, new_unread: Vec<Message> },
    /// A fresh one-time code just arrived.
    Otp(OtpRow),
    AccountAdded(Account),
    AccountRemoved(String),
    Error { account_id: Option<String>, msg: String },
    Info(String),
}

struct Shared {
    db: Db,
    auth: Auth,
    http: reqwest::Client,
    cfg: crate::config::SharedConfig,
    events: Sender<Event>,
    active: AtomicBool,
    nudge: Notify,
}

pub struct Engine {
    rt: Runtime,
    s: Arc<Shared>,
    tasks: Mutex<HashMap<String, JoinHandle<()>>>,
}

impl Engine {
    pub fn start(db: Db, cfg: Config) -> Result<(Arc<Engine>, Receiver<Event>)> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().thread_name("midmail-io").build()?;
        let http = reqwest::Client::builder()
            .user_agent("midmail/0.1")
            .pool_idle_timeout(Duration::from_secs(60))
            .timeout(Duration::from_secs(30))
            .build()?;
        let cfg: crate::config::SharedConfig = Arc::new(std::sync::RwLock::new(cfg));
        let (tx, rx) = async_channel::unbounded();
        let s = Arc::new(Shared {
            auth: Auth::new(cfg.clone(), http.clone()),
            db,
            http,
            cfg,
            events: tx,
            active: AtomicBool::new(true),
            nudge: Notify::new(),
        });
        let eng = Arc::new(Engine { rt, s, tasks: Mutex::new(HashMap::new()) });
        for a in eng.s.db.accounts()? {
            eng.spawn_loop(a);
        }
        Ok((eng, rx))
    }

    pub fn db(&self) -> &Db {
        &self.s.db
    }
    /// Snapshot of the current settings.
    pub fn config(&self) -> Config {
        self.s.cfg.read().unwrap().clone()
    }

    /// Apply + save new settings. Takes effect immediately (next sync, next sign-in).
    pub fn set_config(&self, c: Config) {
        c.save();
        *self.s.cfg.write().unwrap() = c;
        self.s.nudge.notify_waiters();
    }

    /// Tell the engine whether a midmail window is focused (faster polling) or not.
    pub fn set_active(&self, active: bool) {
        self.s.active.store(active, Ordering::Relaxed);
        if active {
            self.s.nudge.notify_waiters();
        }
    }

    /// Sync right now (used on window focus / manual refresh).
    pub fn refresh(&self) {
        self.s.nudge.notify_waiters();
    }

    pub fn add_account(self: &Arc<Self>, p: Provider) {
        let me = self.clone();
        self.rt.spawn(async move {
            match me.s.auth.login(p).await {
                Ok((email, tokens)) => {
                    let acc = Account::new(p, &email);
                    let r: Result<()> = async {
                        me.s.auth.save(&acc.id, tokens).await?;
                        me.s.db.upsert_account(&acc)?;
                        Ok(())
                    }
                    .await;
                    match r {
                        Ok(()) => {
                            me.emit(Event::AccountAdded(acc.clone()));
                            me.spawn_loop(acc);
                        }
                        Err(e) => me.emit(Event::Error { account_id: None, msg: format!("{e:#}") }),
                    }
                }
                Err(e) => me.emit(Event::Error { account_id: None, msg: format!("{e:#}") }),
            }
        });
    }

    pub fn remove_account(self: &Arc<Self>, id: &str) {
        if let Some(h) = self.tasks.lock().unwrap().remove(id) {
            h.abort();
        }
        let me = self.clone();
        let id = id.to_string();
        self.rt.spawn(async move {
            me.s.auth.forget(&id).await;
            let _ = me.s.db.remove_account(&id);
            me.emit(Event::AccountRemoved(id));
        });
    }

    // ---------- message actions (optimistic: local DB first, then remote) ----------

    pub fn mark_read(self: &Arc<Self>, m: &Message, read: bool) {
        let _ = self.s.db.set_unread(&m.id, !read);
        self.remote_action(m.clone(), move |http, tok, acc, m| {
            Box::pin(async move {
                match acc.provider {
                    Provider::Gmail => gmail::set_read(&http, &tok, &m.remote_id, read).await,
                    Provider::Outlook => graph::set_read(&http, &tok, &m.remote_id, read).await,
                }
            })
        });
    }

    pub fn archive(self: &Arc<Self>, m: &Message) {
        let _ = self.s.db.delete_remote(&m.account_id, &m.remote_id);
        self.remote_action(m.clone(), |http, tok, acc, m| {
            Box::pin(async move {
                match acc.provider {
                    Provider::Gmail => gmail::archive(&http, &tok, &m.remote_id).await,
                    Provider::Outlook => graph::archive(&http, &tok, &m.remote_id).await,
                }
            })
        });
    }

    pub fn trash(self: &Arc<Self>, m: &Message) {
        let _ = self.s.db.delete_remote(&m.account_id, &m.remote_id);
        self.remote_action(m.clone(), |http, tok, acc, m| {
            Box::pin(async move {
                match acc.provider {
                    Provider::Gmail => gmail::trash(&http, &tok, &m.remote_id).await,
                    Provider::Outlook => graph::trash(&http, &tok, &m.remote_id).await,
                }
            })
        });
    }

    /// Hide a mail until `until` (unix secs). Local only; it stays in the server inbox and resurfaces on top.
    pub fn snooze(&self, m: &Message, until: i64) {
        let _ = self.s.db.snooze(&m.id, until);
    }

    pub fn unsnooze(&self, m: &Message) {
        let _ = self.s.db.snooze(&m.id, 0);
    }

    pub fn send(self: &Arc<Self>, d: Draft) {
        let me = self.clone();
        self.rt.spawn(async move {
            let r: Result<()> = async {
                let acc = me
                    .s
                    .db
                    .accounts()?
                    .into_iter()
                    .find(|a| a.id == d.account_id)
                    .ok_or_else(|| anyhow!("account not found"))?;
                let tok = me.s.auth.access_token(acc.provider, &acc.id).await?;
                match acc.provider {
                    Provider::Gmail => gmail::send(&me.s.http, &tok, &acc.email, &d).await,
                    Provider::Outlook => graph::send(&me.s.http, &tok, &d).await,
                }
            }
            .await;
            me.emit(match r {
                Ok(()) => Event::Info("Sent".into()),
                Err(e) => Event::Error { account_id: Some(d.account_id.clone()), msg: format!("Send failed: {e:#}") },
            });
        });
    }

    // ---------- pin / mute ----------
    pub fn set_pinned(&self, m: &Message, on: bool) {
        let _ = self.s.db.set_pinned(&m.id, on);
    }

    pub fn set_muted(&self, m: &Message, on: bool) {
        let _ = self.s.db.set_thread_muted(&m.account_id, &m.thread_id, &m.id, on);
    }

    // ---------- unsubscribe ----------
    /// RFC 8058 one-click: POST `List-Unsubscribe=One-Click`. Resolves to whether the server said OK.
    pub fn unsubscribe_one_click(&self, url: String) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let http = self.s.http.clone();
        self.rt.spawn(async move {
            let ok = match http.post(&url).header("Content-Type", "application/x-www-form-urlencoded").body("List-Unsubscribe=One-Click").send().await {
                Ok(r) => r.status().is_success() || r.status().is_redirection(),
                Err(_) => false,
            };
            let _ = tx.send(ok);
        });
        rx
    }

    // ---------- self-update ----------
    /// Check GitHub, download and unpack a newer build next to the running exe.
    /// Ok(Some(build)) = installed, restart to use it.
    pub fn update(&self) -> tokio::sync::oneshot::Receiver<Result<Option<u64>, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let http = self.s.http.clone();
        self.rt.spawn(async move {
            let r = async {
                let Some(rel) = crate::update::latest(&http).await? else { return Ok(None) };
                if !cfg!(windows) {
                    return Ok(None);
                }
                let zip = crate::update::download(&http, &rel).await?;
                let dir = std::env::current_exe()?.parent().ok_or_else(|| anyhow::anyhow!("no exe dir"))?.to_path_buf();
                tokio::task::spawn_blocking(move || crate::update::install(&zip, &dir)).await??;
                Ok::<_, anyhow::Error>(Some(rel.build))
            }
            .await
            .map_err(|e| format!("{e:#}"));
            let _ = tx.send(r);
        });
        rx
    }

    // ---------- ✨ AI ----------
    pub fn ai_ready(&self) -> bool {
        !self.s.cfg.read().unwrap().anthropic_api_key.trim().is_empty()
    }

    pub fn ask_ai(&self, system: &'static str, user: String) -> tokio::sync::oneshot::Receiver<Result<String, String>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let http = self.s.http.clone();
        let (key, model) = {
            let c = self.s.cfg.read().unwrap();
            (c.anthropic_api_key.clone(), if c.ai_model.trim().is_empty() { crate::ai::DEFAULT_MODEL.to_string() } else { c.ai_model.clone() })
        };
        self.rt.spawn(async move {
            let r = crate::ai::ask(&http, &key, &model, system, &user).await.map_err(|e| format!("{e:#}"));
            let _ = tx.send(r);
        });
        rx
    }

    /// A code was typed/filled — stop offering it.
    pub fn mark_otp_used(&self, msg_id: &str) {
        let _ = self.s.db.mark_otp_used(msg_id);
    }

    // ---------- internals ----------

    fn emit(&self, e: Event) {
        let _ = self.s.events.try_send(e);
    }

    /// Re-download one Gmail message (bodies saved before links were kept). Resolves to the fresh copy.
    pub fn refetch(self: &Arc<Self>, m: &Message) -> tokio::sync::oneshot::Receiver<Option<Message>> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let me = self.clone();
        let m = m.clone();
        self.rt.spawn(async move {
            let r: Result<Option<Message>> = async {
                let acc = me.s.db.accounts()?.into_iter().find(|a| a.id == m.account_id).ok_or_else(|| anyhow!("account not found"))?;
                if acc.provider != Provider::Gmail {
                    return Ok(None);
                }
                let tok = me.s.auth.access_token(acc.provider, &acc.id).await?;
                if let gmail::Fetched::Msg(fresh) = gmail::fetch_one(&me.s.http, &tok, &acc.id, &m.remote_id).await? {
                    me.s.db.upsert_message(&fresh)?;
                    return Ok(me.s.db.get_message(&m.id)?);
                }
                Ok(None)
            }
            .await;
            let _ = tx.send(r.ok().flatten());
        });
        rx
    }

    fn remote_action<F>(self: &Arc<Self>, m: Message, f: F)
    where
        F: FnOnce(reqwest::Client, String, Account, Message) -> futures::future::BoxFuture<'static, Result<()>> + Send + 'static,
    {
        let me = self.clone();
        self.rt.spawn(async move {
            let r: Result<()> = async {
                let acc = me
                    .s
                    .db
                    .accounts()?
                    .into_iter()
                    .find(|a| a.id == m.account_id)
                    .ok_or_else(|| anyhow!("account not found"))?;
                let tok = me.s.auth.access_token(acc.provider, &acc.id).await?;
                f(me.s.http.clone(), tok, acc, m.clone()).await
            }
            .await;
            if let Err(e) = r {
                me.emit(Event::Error { account_id: Some(m.account_id.clone()), msg: format!("{e:#}") });
                me.s.nudge.notify_waiters(); // resync to repair the optimistic change
            }
        });
    }

    /// Download a sender's logo in the background; the receiver says whether we now have one.
    pub fn fetch_logo(&self, domain: String) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.rt.spawn(async move {
            let ok = crate::logo::fetch(&domain).await;
            let _ = tx.send(ok);
        });
        rx
    }

    fn spawn_loop(self: &Arc<Self>, acc: Account) {
        let me = self.clone();
        let id = acc.id.clone();
        let h = self.rt.spawn(async move { me.poll_loop(acc).await });
        if let Some(old) = self.tasks.lock().unwrap().insert(id, h) {
            old.abort();
        }
    }

    async fn poll_loop(self: Arc<Self>, acc: Account) {
        let mut failures = 0u32;
        loop {
            match self.tick(&acc).await {
                Ok(()) => failures = 0,
                Err(e) => {
                    failures += 1;
                    self.emit(Event::Error { account_id: Some(acc.id.clone()), msg: format!("{e:#}") });
                }
            }
            let base = if self.s.active.load(Ordering::Relaxed) { self.s.cfg.read().unwrap().poll_active_secs } else { self.s.cfg.read().unwrap().poll_idle_secs };
            let wait = Duration::from_secs((base.max(2) << failures.min(5)).min(300));
            let notified = self.s.nudge.notified();
            tokio::pin!(notified);
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = &mut notified => {}
            }
        }
    }

    async fn tick(&self, acc: &Account) -> Result<()> {
        let tok = self.s.auth.access_token(acc.provider, &acc.id).await?;
        let state = self.s.db.get_state(&acc.id)?;
        let res = match acc.provider {
            Provider::Gmail => gmail::sync(&self.s.http, &tok, &acc.id, state.as_deref()).await?,
            Provider::Outlook => graph::sync(&self.s.http, &tok, &acc.id, state.as_deref()).await?,
        };

        let mut changed = !res.removed.is_empty();
        let mut new_unread = Vec::new();
        for m in &res.upserts {
            let inserted = self.s.db.upsert_message(m)?;
            changed |= inserted || state.is_some();
            if inserted && m.unread {
                // OTP detection only for mail that just arrived
                if now() - m.date <= OTP_MAX_AGE_SECS {
                    if let Some(o) = otp::extract(&m.subject, &format!("{}\n{}", m.snippet, m.body), &m.from_name, &m.from_addr) {
                        let row = OtpRow {
                            msg_id: m.id.clone(),
                            account_id: acc.id.clone(),
                            code: o.code,
                            issuer: o.issuer,
                            subject: m.subject.clone(),
                            received: m.date,
                        };
                        if self.s.db.record_otp(&row)? {
                            self.emit(Event::Otp(row));
                        }
                    }
                }
                if state.is_some() {
                    new_unread.push(m.clone());
                }
            }
        }
        for rid in &res.removed {
            self.s.db.delete_remote(&acc.id, rid)?;
        }
        self.s.db.set_state(&acc.id, Some(&res.new_state))?;
        if changed || state.is_none() {
            self.s.db.prune(&acc.id, KEEP_PER_ACCOUNT)?;
            self.emit(Event::Synced { account_id: acc.id.clone(), new_unread });
        }
        Ok(())
    }
}
